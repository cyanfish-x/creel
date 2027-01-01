//! M2a 统一运行时托管基础设施：
//! - `process_tree`: 受管子进程与 Windows Job Object 进程树清理；
//! - `transport`: 单读循环、串行写端、多路 JSON-RPC 响应与反向调用路由；
//! - `manager`: 实例代次、单写者会话绑定、配置失效排空、维护互斥与安全空闲回收。

pub(crate) mod manager;
pub(crate) mod process_tree;
pub(crate) mod session_hub;
pub(crate) mod subagent_hub;
pub(crate) mod transport;

#[allow(unused_imports)]
pub(crate) use manager::{
    IdleCandidate, IdentityKey, InstanceLease, InstanceState, MaintenanceGuard, RuntimeError,
    RuntimeKey, RuntimeManager, ShutdownHandle,
};
#[allow(unused_imports)]
pub(crate) use process_tree::ManagedProcess;
#[allow(unused_imports)]
pub(crate) use session_hub::{
    ApprovalDelivery, ManagedTurnSnapshot, SessionEventEnvelope, SessionEventHub,
    SessionEventKind, SessionMetadata, SessionRecoverySnapshot, RUNTIME_SESSION_EVENT,
};
#[allow(unused_imports)]
pub(crate) use subagent_hub::{
    SubAgentEventEnvelope, SubAgentEventKind, SubAgentHub, SubAgentOpenResult, SubAgentSink,
    TauriSubAgentSink, RUNTIME_SUBAGENT_EVENT,
};
#[allow(unused_imports)]
pub(crate) use transport::{
    InboundItem, JsonRpcTransport, Notification, RpcError, ServerRequest, TransportConfig,
    TransportError, TransportStreams,
};
