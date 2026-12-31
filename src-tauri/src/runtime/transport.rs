//! 单读循环、串行写端、多路复用 JSON-RPC stdio 传输层。
//!
//! 约束：
//! - 每实例只有一个持续读取 stdout 的任务，任何 RPC 调用方都不得直接读取管道；
//! - 写端由单个写任务串行提交完整换行分隔 JSON，防止多调用交错截断；
//! - 响应按 RPC ID 精准分发，反向调用（服务端请求）与普通通知走独立通道；
//! - 单读循环绝不因普通通知慢消费阻塞 RPC 响应或反向审批请求；
//! - 入站反向请求与通知由 RAII `InboundItem` 跟踪待处理计数，供空闲回收临界区复核；
//! - 传输断开或 EOF 时立即失败所有在途 RPC，绝不悬挂等待者。
#![allow(dead_code)]
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fmt,
    ops::Deref,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RpcId {
    Number(u64),
    String(String),
}

impl RpcId {
    fn from_value(v: &Value) -> Option<Self> {
        if let Some(n) = v.as_u64() {
            Some(Self::Number(n))
        } else {
            v.as_str().map(|s| Self::String(s.to_owned()))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RpcError {
    pub code: Option<i64>,
    pub message: String,
    pub data: Option<Value>,
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TransportError {
    Rpc(RpcError),
    Timeout { method: String },
    Disconnected(String),
    WriteFailed(String),
    InvalidResponse(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportError::Rpc(err) => write!(f, "{}", err.message),
            TransportError::Timeout { method } => write!(f, "RPC {method} timed out"),
            TransportError::Disconnected(reason) => write!(f, "Transport disconnected: {reason}"),
            TransportError::WriteFailed(err) => write!(f, "Transport write failed: {err}"),
            TransportError::InvalidResponse(err) => write!(f, "Invalid RPC response: {err}"),
        }
    }
}

/// 服务端发起的反向调用（如权限审批、运行时偏好请求），必须携带 `id` 与 `method`。
#[derive(Clone, Debug)]
pub(crate) struct ServerRequest {
    pub id: Value,
    pub method: String,
    pub params: Value,
    pub raw: Value,
}

/// 服务端推送的普通通知（无 `id`，有 `method`）。
#[derive(Clone, Debug)]
pub(crate) struct Notification {
    pub method: String,
    pub params: Value,
    pub raw: Value,
}

/// 带待处理计数守卫的入站条目：入队时递增，消费端处理完并 Drop 时才递减，
/// 消除 `recv()` 到 `RuntimeManager::apply_change()` 之间的回收竞态空窗。
pub(crate) struct InboundItem<T> {
    item: T,
    shared: Arc<SharedState>,
}

impl<T> InboundItem<T> {
    fn new(item: T, shared: Arc<SharedState>) -> Self {
        shared.pending_inbound.fetch_add(1, Ordering::AcqRel);
        Self { item, shared }
    }
}

impl<T> Deref for InboundItem<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.item
    }
}

impl<T> Drop for InboundItem<T> {
    fn drop(&mut self) {
        self.shared.pending_inbound.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TransportConfig {
    /// 是否自动补充 `"jsonrpc": "2.0"` 字段。
    pub inject_jsonrpc_version: bool,
    pub write_channel_capacity: usize,
    pub notification_channel_capacity: usize,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            inject_jsonrpc_version: true,
            write_channel_capacity: 128,
            notification_channel_capacity: 512,
        }
    }
}

struct SharedState {
    next_id: AtomicU64,
    in_flight: AtomicUsize,
    pending_inbound: AtomicUsize,
    dropped_notifications: AtomicU64,
    consecutive_timeouts: AtomicU32,
    closed: AtomicBool,
    close_stdin_tx: watch::Sender<bool>,
    pending: Mutex<HashMap<RpcId, oneshot::Sender<Result<Value, TransportError>>>>,
    closed_tx: watch::Sender<Option<String>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl SharedState {
    fn mark_closed(&self, reason: String) {
        let _ = self.close_stdin_tx.send(true);
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.closed_tx.send(Some(reason.clone()));
        let waiters: Vec<_> = {
            let mut map = self.pending.lock().unwrap();
            map.drain().map(|(_, tx)| tx).collect()
        };
        for tx in waiters {
            let _ = tx.send(Err(TransportError::Disconnected(reason.clone())));
        }
    }
}

struct InFlightGuard {
    shared: Arc<SharedState>,
    rpc_id: Option<RpcId>,
}

impl InFlightGuard {
    fn disarm(&mut self) {
        self.rpc_id = None;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Some(id) = self.rpc_id.take() {
            self.shared.pending.lock().unwrap().remove(&id);
        }
        self.shared.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 传给实例控制循环的入站事件流与断连通知。
pub(crate) struct TransportStreams {
    pub requests: mpsc::UnboundedReceiver<InboundItem<ServerRequest>>,
    pub notifications: mpsc::Receiver<InboundItem<Notification>>,
    pub closed: watch::Receiver<Option<String>>,
}

/// 可克隆的异步 JSON-RPC 传输句柄，多个任务可并发发起 RPC 或回复审批。
#[derive(Clone)]
pub(crate) struct JsonRpcTransport {
    shared: Arc<SharedState>,
    write_tx: mpsc::Sender<String>,
    inject_jsonrpc: bool,
}

impl JsonRpcTransport {
    pub(crate) fn spawn<W, R>(
        writer: W,
        reader: R,
        config: TransportConfig,
    ) -> (Self, TransportStreams)
    where
        W: AsyncWrite + Send + Unpin + 'static,
        R: AsyncRead + Send + Unpin + 'static,
    {
        let (write_tx, mut write_rx) = mpsc::channel::<String>(config.write_channel_capacity);
        let (req_tx, req_rx) = mpsc::unbounded_channel::<InboundItem<ServerRequest>>();
        let (notif_tx, notif_rx) =
            mpsc::channel::<InboundItem<Notification>>(config.notification_channel_capacity);
        let (closed_tx, closed_rx) = watch::channel(None::<String>);
        let (close_stdin_tx, mut close_stdin_rx) = watch::channel(false);

        let shared = Arc::new(SharedState {
            next_id: AtomicU64::new(1),
            in_flight: AtomicUsize::new(0),
            pending_inbound: AtomicUsize::new(0),
            dropped_notifications: AtomicU64::new(0),
            consecutive_timeouts: AtomicU32::new(0),
            closed: AtomicBool::new(false),
            close_stdin_tx,
            pending: Mutex::new(HashMap::new()),
            closed_tx,
            tasks: Mutex::new(Vec::new()),
        });

        let write_shared = shared.clone();
        let writer_task = tokio::spawn(async move {
            let mut writer = writer;
            loop {
                tokio::select! {
                    biased;
                    _ = async {
                        let _ = close_stdin_rx.wait_for(|&closed| closed).await;
                    } => {
                        break;
                    }
                    maybe_line = write_rx.recv() => {
                        let Some(line) = maybe_line else {
                            let _ = writer.shutdown().await;
                            return;
                        };
                        if let Err(err) = writer.write_all(line.as_bytes()).await {
                            write_shared.mark_closed(format!("stdin write error: {err}"));
                            break;
                        }
                        if let Err(err) = writer.flush().await {
                            write_shared.mark_closed(format!("stdin flush error: {err}"));
                            break;
                        }
                    }
                }
            }
            let _ = writer.shutdown().await;
        });

        let read_shared = shared.clone();
        let reader_task = tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                            continue;
                        };
                        let has_method = msg
                            .get("method")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty());
                        let id_val = msg.get("id").filter(|v| !v.is_null());

                        if has_method {
                            let method = msg["method"].as_str().unwrap_or_default().to_owned();
                            let params = msg.get("params").cloned().unwrap_or(Value::Null);
                            if let Some(id) = id_val {
                                let req = InboundItem::new(
                                    ServerRequest {
                                        id: id.clone(),
                                        method,
                                        params,
                                        raw: msg,
                                    },
                                    read_shared.clone(),
                                );
                                if req_tx.send(req).is_err() {
                                    read_shared
                                        .mark_closed("server request receiver dropped".into());
                                    break;
                                }
                            } else {
                                let notif = InboundItem::new(
                                    Notification {
                                        method,
                                        params,
                                        raw: msg,
                                    },
                                    read_shared.clone(),
                                );
                                // 非阻塞投递普通通知：慢消费者不得阻塞唯一 stdout 读循环、RPC 响应或审批请求。
                                match notif_tx.try_send(notif) {
                                    Ok(()) => {}
                                    Err(mpsc::error::TrySendError::Full(dropped)) => {
                                        drop(dropped);
                                        read_shared
                                            .dropped_notifications
                                            .fetch_add(1, Ordering::AcqRel);
                                    }
                                    Err(mpsc::error::TrySendError::Closed(dropped)) => {
                                        drop(dropped);
                                        read_shared
                                            .mark_closed("notification receiver dropped".into());
                                        break;
                                    }
                                }
                            }
                        } else if let Some(rpc_id) = id_val.and_then(RpcId::from_value) {
                            let waiter = read_shared.pending.lock().unwrap().remove(&rpc_id);
                            if let Some(tx) = waiter {
                                read_shared.consecutive_timeouts.store(0, Ordering::Release);
                                let reply = if let Some(err) =
                                    msg.get("error").filter(|v| !v.is_null())
                                {
                                    Err(TransportError::Rpc(RpcError {
                                        code: err.get("code").and_then(Value::as_i64),
                                        message: err
                                            .get("message")
                                            .and_then(Value::as_str)
                                            .unwrap_or("RPC error")
                                            .to_owned(),
                                        data: err.get("data").cloned(),
                                    }))
                                } else if let Some(res) = msg.get("result") {
                                    Ok(res.clone())
                                } else {
                                    Err(TransportError::InvalidResponse(
                                        "missing result and error fields".into(),
                                    ))
                                };
                                let _ = tx.send(reply);
                            }
                        }
                    }
                    Ok(None) => {
                        read_shared.mark_closed("eof".into());
                        break;
                    }
                    Err(err) => {
                        read_shared.mark_closed(format!("stdout read error: {err}"));
                        break;
                    }
                }
            }
        });

        shared.tasks.lock().unwrap().push(writer_task);
        shared.tasks.lock().unwrap().push(reader_task);

        let transport = Self {
            shared,
            write_tx,
            inject_jsonrpc: config.inject_jsonrpc_version,
        };
        let streams = TransportStreams {
            requests: req_rx,
            notifications: notif_rx,
            closed: closed_rx,
        };
        (transport, streams)
    }

    fn encode_frame(&self, mut msg: Value) -> String {
        if self.inject_jsonrpc {
            if let Some(obj) = msg.as_object_mut() {
                obj.entry("jsonrpc".to_owned())
                    .or_insert_with(|| json!("2.0"));
            }
        }
        let mut s = msg.to_string();
        s.push('\n');
        s
    }

    async fn send_frame(&self, msg: Value) -> Result<(), TransportError> {
        if self.is_closing_or_closed() {
            return Err(TransportError::Disconnected("transport closing or closed".into()));
        }
        let line = self.encode_frame(msg);
        self.write_tx
            .send(line)
            .await
            .map_err(|_| TransportError::WriteFailed("writer channel closed".into()))
    }

    /// 发起一次带超时的 JSON-RPC 调用；响应由独立单读循环路由回来。
    pub(crate) async fn call(
        &self,
        method: &str,
        params: Value,
        call_timeout: Duration,
    ) -> Result<Value, TransportError> {
        if self.is_closing_or_closed() {
            return Err(TransportError::Disconnected("transport closing or closed".into()));
        }
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let rpc_id = RpcId::Number(id);
        let (tx, rx) = oneshot::channel();

        self.shared.in_flight.fetch_add(1, Ordering::AcqRel);
        let mut guard = InFlightGuard {
            shared: self.shared.clone(),
            rpc_id: Some(rpc_id.clone()),
        };

        {
            let mut pending = self.shared.pending.lock().unwrap();
            if self.is_closing_or_closed() {
                return Err(TransportError::Disconnected("transport closing or closed".into()));
            }
            pending.insert(rpc_id, tx);
        }

        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = self.send_frame(payload).await {
            return Err(err);
        }

        match timeout(call_timeout, rx).await {
            Ok(Ok(res)) => {
                guard.disarm();
                res
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(TransportError::Disconnected(
                    "response channel dropped".into(),
                ))
            }
            Err(_) => {
                self.shared
                    .consecutive_timeouts
                    .fetch_add(1, Ordering::AcqRel);
                Err(TransportError::Timeout {
                    method: method.to_owned(),
                })
            }
        }
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) -> Result<(), TransportError> {
        self.send_frame(json!({
            "method": method,
            "params": params,
        }))
        .await
    }

    pub(crate) async fn reply_result(
        &self,
        id: Value,
        result: Value,
    ) -> Result<(), TransportError> {
        self.send_frame(json!({
            "id": id,
            "result": result,
        }))
        .await
    }

    pub(crate) async fn reply_error(
        &self,
        id: Value,
        code: i64,
        message: &str,
    ) -> Result<(), TransportError> {
        self.send_frame(json!({
            "id": id,
            "error": {
                "code": code,
                "message": message,
            }
        }))
        .await
    }

    pub(crate) fn in_flight_rpcs(&self) -> usize {
        self.shared.in_flight.load(Ordering::Acquire)
    }

    /// 尚未被消费端处理完毕的入站反向请求与通知总数。
    pub(crate) fn pending_inbound(&self) -> usize {
        self.shared.pending_inbound.load(Ordering::Acquire)
    }

    /// 读取并清零因慢消费者溢出的通知数量（用于触发权威快照重同步）。
    pub(crate) fn take_notification_overflow(&self) -> u64 {
        self.shared
            .dropped_notifications
            .swap(0, Ordering::AcqRel)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire)
    }

    pub(crate) fn is_closing_or_closed(&self) -> bool {
        self.shared.closed.load(Ordering::Acquire) || *self.shared.close_stdin_tx.borrow()
    }

    pub(crate) fn consecutive_timeouts(&self) -> u32 {
        self.shared.consecutive_timeouts.load(Ordering::Acquire)
    }

    /// 拒绝后续出站写入并可靠通知写任务关闭 stdin（基于 watch 状态，无唤醒丢失风险）。
    pub(crate) fn close_stdin(&self) {
        let _ = self.shared.close_stdin_tx.send(true);
    }

    /// 强制结束读写任务并立即失败所有在途 RPC。
    pub(crate) fn force_close(&self, reason: &str) {
        self.shared.mark_closed(reason.to_owned());
        let handles: Vec<JoinHandle<()>> = self.shared.tasks.lock().unwrap().drain(..).collect();
        for h in handles {
            h.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

    async fn write_line(w: &mut (impl AsyncWrite + Unpin), val: Value) {
        let mut s = val.to_string();
        s.push('\n');
        w.write_all(s.as_bytes()).await.unwrap();
        w.flush().await.unwrap();
    }

    #[tokio::test]
    async fn multiplexes_out_of_order_rpcs_reverse_requests_and_notifications() {
        let (client_in, server_read) = duplex(8192);
        let (mut server_write, client_out) = duplex(8192);

        let (transport, mut streams) =
            JsonRpcTransport::spawn(client_in, client_out, TransportConfig::default());

        let t1 = transport.clone();
        let t2 = transport.clone();
        let call1 = tokio::spawn(async move {
            t1.call("session/send", json!({"n": 1}), Duration::from_secs(3))
                .await
        });
        let call2 = tokio::spawn(async move {
            t2.call("session/list", json!({"limit": 1}), Duration::from_secs(3))
                .await
        });

        let mut server_lines = BufReader::new(server_read).lines();
        let first: Value =
            serde_json::from_str(&server_lines.next_line().await.unwrap().unwrap()).unwrap();
        let second: Value =
            serde_json::from_str(&server_lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(first["jsonrpc"], "2.0");
        assert_eq!(second["jsonrpc"], "2.0");
        assert_ne!(first["id"], second["id"]);

        // 穿插通知与反向审批请求，同时测试 "error": null 仍视为成功响应。
        write_line(
            &mut server_write,
            json!({"method": "session/event", "params": {"type": "turn.started", "turnId": "t1"}}),
        )
        .await;
        write_line(
            &mut server_write,
            json!({"id": "perm-99", "method": "interaction/requestPermission", "params": {"toolName": "Write"}}),
        )
        .await;
        write_line(
            &mut server_write,
            json!({"id": second["id"], "result": {"which": second["method"]}, "error": null}),
        )
        .await;
        write_line(
            &mut server_write,
            json!({"id": first["id"], "result": {"which": first["method"]}}),
        )
        .await;

        let r1 = call1.await.unwrap().unwrap();
        let r2 = call2.await.unwrap().unwrap();
        assert_eq!(r1["which"], "session/send");
        assert_eq!(r2["which"], "session/list");
        assert_eq!(transport.in_flight_rpcs(), 0);

        // 入站未消费完毕前 pending_inbound > 0，消费并 Drop 后归零。
        assert_eq!(transport.pending_inbound(), 2);
        let notif = streams.notifications.recv().await.unwrap();
        assert_eq!(notif.method, "session/event");
        assert_eq!(notif.params["turnId"], "t1");
        assert_eq!(transport.pending_inbound(), 2);
        drop(notif);
        assert_eq!(transport.pending_inbound(), 1);

        let req = streams.requests.recv().await.unwrap();
        assert_eq!(req.id, json!("perm-99"));
        assert_eq!(req.method, "interaction/requestPermission");
        transport
            .reply_result(req.id.clone(), json!({"decision": "allow"}))
            .await
            .unwrap();
        drop(req);
        assert_eq!(transport.pending_inbound(), 0);

        let reply: Value =
            serde_json::from_str(&server_lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(reply["id"], "perm-99");
        assert_eq!(reply["result"]["decision"], "allow");
    }

    #[tokio::test]
    async fn full_notification_queue_never_blocks_rpc_or_approvals() {
        let (client_in, server_read) = duplex(8192);
        let (mut server_write, client_out) = duplex(8192);
        let cfg = TransportConfig {
            notification_channel_capacity: 2,
            ..TransportConfig::default()
        };
        let (transport, mut streams) = JsonRpcTransport::spawn(client_in, client_out, cfg);

        // 灌满通知缓冲（容量 2）并继续发送 5 条，读循环不得阻塞。
        for i in 0..7 {
            write_line(
                &mut server_write,
                json!({"method": "session/event", "params": {"seq": i}}),
            )
            .await;
        }
        // 紧接着发送审批反向调用与 RPC 响应，必须畅通无阻。
        let t = transport.clone();
        let rpc = tokio::spawn(async move {
            t.call("session/stop", json!({}), Duration::from_secs(2))
                .await
        });
        let mut server_lines = BufReader::new(server_read).lines();
        let req_line: Value =
            serde_json::from_str(&server_lines.next_line().await.unwrap().unwrap()).unwrap();
        write_line(
            &mut server_write,
            json!({"id": "perm-1", "method": "interaction/requestPermission", "params": {}}),
        )
        .await;
        write_line(
            &mut server_write,
            json!({"id": req_line["id"], "result": {"stopped": true}}),
        )
        .await;

        assert_eq!(rpc.await.unwrap().unwrap()["stopped"], true);
        let perm = streams.requests.recv().await.unwrap();
        assert_eq!(perm.id, json!("perm-1"));
        assert!(transport.take_notification_overflow() >= 5);
    }

    #[tokio::test]
    async fn timeout_cleans_waiter_without_disrupting_reader_or_disconnect_fails_all() {
        let (client_in, server_read) = duplex(8192);
        let (mut server_write, client_out) = duplex(8192);

        let (transport, mut streams) =
            JsonRpcTransport::spawn(client_in, client_out, TransportConfig::default());

        let err = transport
            .call("slow/op", json!({}), Duration::from_millis(60))
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Timeout { ref method } if method == "slow/op"));
        assert_eq!(transport.in_flight_rpcs(), 0);
        assert_eq!(transport.consecutive_timeouts(), 1);

        write_line(
            &mut server_write,
            json!({"method": "session/event", "params": {"type": "ping"}}),
        )
        .await;
        assert_eq!(
            streams.notifications.recv().await.unwrap().params["type"],
            "ping"
        );

        let t1 = transport.clone();
        let t2 = transport.clone();
        let c1 =
            tokio::spawn(async move { t1.call("op/a", json!({}), Duration::from_secs(5)).await });
        let c2 =
            tokio::spawn(async move { t2.call("op/b", json!({}), Duration::from_secs(5)).await });

        let mut server_lines = BufReader::new(server_read).lines();
        for _ in 0..3 {
            let _ = server_lines.next_line().await.unwrap().unwrap();
        }
        assert_eq!(transport.in_flight_rpcs(), 2);

        drop(server_write);

        assert!(matches!(
            c1.await.unwrap(),
            Err(TransportError::Disconnected(_))
        ));
        assert!(matches!(
            c2.await.unwrap(),
            Err(TransportError::Disconnected(_))
        ));
        assert_eq!(transport.in_flight_rpcs(), 0);
        assert!(transport.is_closed());
        streams.closed.changed().await.unwrap();
        assert_eq!(streams.closed.borrow().as_deref(), Some("eof"));
    }

    #[tokio::test]
    async fn close_stdin_immediately_delivers_eof_and_rejects_new_calls() {
        let (client_in, server_read) = duplex(1024);
        let (_server_write, client_out) = duplex(1024);

        let (transport, _streams) =
            JsonRpcTransport::spawn(client_in, client_out, TransportConfig::default());
        // 在 writer_task 可能尚未进入 select! 时立即调用 close_stdin，验证绝无唤醒丢失。
        transport.close_stdin();
        assert!(transport.is_closing_or_closed());

        let mut server_lines = BufReader::new(server_read).lines();
        let eof = timeout(Duration::from_millis(200), server_lines.next_line())
            .await
            .expect("peer should receive stdin EOF promptly")
            .unwrap();
        assert!(eof.is_none());

        let err = transport
            .call("after/close", json!({}), Duration::from_millis(200))
            .await
            .unwrap_err();
        assert!(matches!(err, TransportError::Disconnected(_)));
    }
}
