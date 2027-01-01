use super::*;
use crate::{agent::HistoryCache, token_stats::TokenBatch};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};

fn searchable_text(messages: &[Value]) -> String {
    replay(messages)["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| [t["question"].as_str(), t["reply"].as_str()])
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct IndexedSession {
    updated: Value,
    body: String,
    events: Arc<Vec<crate::token_stats::TokenEvent>>,
}

fn token_event(message: &Value, cwd: &str) -> Option<crate::token_stats::TokenEvent> {
    let info = &message["info"];
    if info["role"] != "assistant" {
        return None;
    }
    let t = &info["tokens"];
    let read = t["cache"]["read"].as_u64().unwrap_or_default();
    let write = t["cache"]["write"].as_u64().unwrap_or_default();
    let output = t["output"].as_u64()?;
    let input = t["input"].as_u64()?;
    let total = t["total"].as_u64().unwrap_or(input.saturating_add(output));
    Some(crate::token_stats::TokenEvent {
        ts: info["time"]["created"].as_i64()?,
        model: info["model"]["modelId"].as_str()?.into(),
        cwd: cwd.into(),
        input: total
            .saturating_sub(output)
            .saturating_sub(read)
            .saturating_sub(write),
        cache_read: read,
        cache_write: write,
        output,
        reasoning: t["reasoning"].as_u64().unwrap_or_default(),
    })
}

type Snapshot = HashMap<String, Arc<IndexedSession>>;

#[derive(Default)]
struct State {
    generation: u64,
    snapshot: Arc<Snapshot>,
    loaded: bool,
    reload_list: bool,
    dirty: HashSet<String>,
}

#[derive(Default)]
pub(crate) struct Index {
    state: Mutex<State>,
    // 仅串行化写入任务，查询始终读取上一次发布的快照。
    writer: tokio::sync::Mutex<()>,
}

impl Index {
    fn snapshot(&self) -> Arc<Snapshot> {
        self.state.lock().unwrap().snapshot.clone()
    }
    pub(crate) fn batches(&self) -> Vec<TokenBatch> {
        self.snapshot()
            .values()
            .map(|s| TokenBatch {
                source: "zcode_desktop",
                events: s.events.clone(),
            })
            .collect()
    }
    pub(crate) fn invalidate(&self, id: &str, path: Option<&Path>) {
        let mut state = self.state.lock().unwrap();
        state.generation += 1;
        // 进程可能在刷新完成前退出。追加失效记录，重启时即使更新时间相同也要重新读取。
        if state.dirty.insert(id.into()) {
            if let Some(path) = path {
                use std::io::Write;
                let record = json!(id).to_string() + "\n";
                if let Err(e) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path.with_extension("dirty"))
                    .and_then(|mut f| f.write_all(record.as_bytes()))
                {
                    eprintln!("ZCode 写入失效记录失败: {e}");
                }
            }
        }
        state.reload_list = true;
    }
    pub(crate) fn clear(&self, path: Option<PathBuf>) {
        let mut state = self.state.lock().unwrap();
        *state = State {
            generation: state.generation + 1,
            loaded: true,
            ..Default::default()
        };
        if let Some(p) = path {
            let _ = std::fs::remove_file(p.with_extension("dirty"));
            if let Err(e) = std::fs::remove_file(p) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("ZCode 索引清理失败: {e}");
                }
            }
        }
    }
    fn current(&self, generation: u64) -> bool {
        self.state.lock().unwrap().generation == generation
    }

    async fn restore(&self, generation: u64, path: Option<&Path>) {
        if self.state.lock().unwrap().loaded {
            return;
        }
        let Some(path) = path else { return };
        let Ok(bytes) = tokio::fs::read(path).await else {
            return;
        };
        let Ok(snapshot) = serde_json::from_slice::<Snapshot>(&bytes) else {
            return;
        };
        let dirty = tokio::fs::read_to_string(path.with_extension("dirty"))
            .await
            .unwrap_or_default();
        let mut state = self.state.lock().unwrap();
        if state.generation == generation {
            state.dirty.extend(
                dirty
                    .lines()
                    .filter_map(|line| serde_json::from_str::<String>(line).ok()),
            );
            state.snapshot = Arc::new(snapshot);
            state.loaded = true;
        }
    }

    async fn publish(
        &self,
        generation: u64,
        items: Snapshot,
        failed: HashSet<String>,
        path: Option<&Path>,
    ) -> bool {
        let items = Arc::new(items);
        let pending = if let Some(path) = path {
            if let Some(dir) = path.parent() {
                let _ = tokio::fs::create_dir_all(dir).await;
            }
            let tmp = path.with_extension("json.tmp");
            let data = items.clone();
            let written = tokio::task::spawn_blocking(move || serde_json::to_vec(&data)).await;
            match written {
                Ok(Ok(bytes)) if tokio::fs::write(&tmp, bytes.as_slice()).await.is_ok() => {
                    Some((tmp, path))
                }
                _ => {
                    eprintln!("ZCode 索引写入失败");
                    None
                }
            }
        } else {
            None
        };
        let mut state = self.state.lock().unwrap();
        if state.generation != generation {
            if let Some((tmp, _)) = pending {
                let _ = std::fs::remove_file(tmp);
            }
            return false;
        }
        if let Some((tmp, path)) = pending {
            if let Err(e) = std::fs::rename(tmp, path) {
                eprintln!("ZCode 索引替换失败: {e}");
            } else {
                let _ = std::fs::remove_file(path.with_extension("dirty"));
            }
        }
        state.snapshot = items;
        state.loaded = true;
        state.dirty = failed;
        state.reload_list = false;
        true
    }

    async fn update(
        &self,
        generation: u64,
        rows: &[Value],
        path: Option<&Path>,
        open: impl std::future::Future<Output = Result<Client>>,
    ) -> bool {
        let dirty = self.state.lock().unwrap().dirty.clone();
        let previous = self.snapshot();
        let mut items = Snapshot::new();
        let mut failed = HashSet::new();
        let mut client = None;
        let mut open = Some(open);
        for row in rows {
            if !self.current(generation) {
                return false;
            }
            let Some(id) = row["nativeId"].as_str() else {
                continue;
            };
            let stamp = &row["updatedAt"];
            if let Some(old) = previous.get(id) {
                items.insert(id.into(), old.clone());
                if !dirty.contains(id) && !stamp.is_null() && old.updated == *stamp {
                    continue;
                }
            }
            if let Some(start) = open.take() {
                client = start.await.ok();
            }
            let data = match client.as_mut() {
                Some(c) => c
                    .call(
                        "session/messages",
                        json!({"sessionId":id,"direction":"forward"}),
                    )
                    .await
                    .ok(),
                None => None,
            };
            let Some(messages) = data.as_ref().and_then(|d| d["messages"].as_array()) else {
                failed.insert(id.to_owned());
                if let Some(old) = items.get_mut(id) {
                    Arc::make_mut(old).updated = Value::Null;
                }
                continue;
            };
            let cwd = row["cwd"].as_str().unwrap_or_default();
            items.insert(
                id.into(),
                Arc::new(IndexedSession {
                    updated: stamp.clone(),
                    body: searchable_text(messages),
                    events: Arc::new(
                        messages
                            .iter()
                            .filter_map(|m| token_event(m, cwd))
                            .collect(),
                    ),
                }),
            );
        }
        if !failed.is_empty() {
            eprintln!("ZCode 有 {} 条会话读取失败，保留已有索引", failed.len());
        }
        let changed = !dirty.is_empty()
            || items.len() != previous.len()
            || items
                .iter()
                .any(|(id, item)| previous.get(id).is_none_or(|old| !Arc::ptr_eq(old, item)));
        self.publish(generation, items, failed, path.filter(|_| changed))
            .await
    }
}

pub(crate) fn schedule(app: &tauri::AppHandle, reload: bool) {
    if crate::verify_root().is_some() {
        return;
    }
    let cache = app.state::<HistoryCache>().inner().clone();
    let list_generation = cache.list_generation(ID);
    let generation = {
        let mut state = cache.zcode_index.state.lock().unwrap();
        state.generation += 1;
        state.reload_list |= reload;
        state.generation
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let index = &cache.zcode_index;
        let _writer = index.writer.lock().await;
        if !index.current(generation) {
            return;
        }
        let path = cache.zcode_index_path();
        index.restore(generation, path.as_deref()).await;
        let cwd = app.state::<crate::Shared>().lock().unwrap().folders[0].clone();
        let manual = app.state::<crate::config::LocalConfigStore>().cli_path(ID);
        let reload = index.state.lock().unwrap().reload_list;
        let rows = if reload {
            let lock = cache.list_lock(ID);
            let _list = lock.lock().await;
            let Ok(rows) = list(&cwd, manual.as_deref()).await else {
                eprintln!("ZCode 刷新会话列表失败");
                return;
            };
            {
                let state = index.state.lock().unwrap();
                if state.generation != generation {
                    return;
                }
                if !cache.store_if_current(ID, list_generation, rows.clone()) {
                    return;
                }
            }
            rows
        } else {
            let Some(rows) = cache.cached_list(ID) else {
                return;
            };
            rows
        };
        if index
            .update(
                generation,
                &rows,
                path.as_deref(),
                Client::open(&cwd, manual.as_deref()),
            )
            .await
        {
            let _ = app.emit_to("main", "history-index-updated", ID);
        }
    });
}

pub(crate) fn search(ctx: crate::adapters::SearchContext<'_>) -> Vec<Value> {
    let rows = ctx.history_cache.cached_list(ID).unwrap_or_default();
    let items = ctx.history_cache.zcode_index.snapshot();
    super::super::history::search_cached_text(&rows, ctx.query, |id| {
        items.get(id).map(|s| s.body.as_str())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(stamp: u64) -> Value {
        json!({"nativeId":"new","cwd":"project","updatedAt":stamp})
    }

    async fn mock_client() -> Result<Client> {
        let (a, b) = tokio::io::duplex(4096);
        let (input, output) = tokio::io::split(a);
        tokio::spawn(async move {
            let (rd, mut wr) = tokio::io::split(b);
            let line = BufReader::new(rd)
                .lines()
                .next_line()
                .await
                .unwrap()
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["params"]["sessionId"], "new");
            let response = json!({"id":request["id"],"result":{"messages":[
                {"info":{"role":"user"},"parts":[{"type":"text","text":"needle"}]},
                {"info":{"role":"assistant","time":{"created":1700000000000_i64},"model":{"modelId":"glm"},"tokens":{"input":8,"output":2}},"parts":[{"type":"text","text":"done"}]}
            ]}});
            wr.write_all(format!("{response}\n").as_bytes())
                .await
                .unwrap();
        });
        Ok(Client::from_pipes(None, output, input))
    }

    #[tokio::test]
    async fn new_session_search_and_stats_survive_failure_retry_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("index.json");
        let index = Index::default();
        index.invalidate("new", Some(&file));
        assert!(index.state.lock().unwrap().reload_list);
        assert!(index.update(1, &[row(1)], Some(&file), mock_client()).await);
        let first = index.snapshot();
        let hits = crate::agent::history::search_cached_text(&[row(1)], "needle", |id| {
            first.get(id).map(|s| s.body.as_str())
        });
        assert_eq!(hits.len(), 1);
        assert!(
            index
                .update(1, &[row(1)], Some(&file), async {
                    panic!("unchanged session reread")
                })
                .await
        );
        assert!(Arc::ptr_eq(&first["new"], &index.snapshot()["new"]));
        assert!(
            index
                .update(1, &[row(2)], Some(&file), async { Err("offline".into()) })
                .await
        );
        assert_eq!(index.snapshot()["new"].body, "needle\ndone");
        assert!(index.state.lock().unwrap().dirty.contains("new"));
        let reopened = Index::default();
        reopened.restore(0, Some(&file)).await;
        assert_eq!(reopened.batches()[0].events[0].total_tokens(), 10);
        assert!(
            reopened
                .update(0, &[row(2)], Some(&file), mock_client())
                .await
        );
        assert_eq!(reopened.snapshot()["new"].updated, 2);
        let batches = reopened.batches();
        let stats = crate::token_stats::TokenStatsStore::default().query(
            "all",
            "zcode_desktop",
            0,
            &HashMap::new(),
            1700000000000,
            &batches,
        );
        assert_eq!(stats["summary"]["totalTokens"], 10);
        assert!(
            reopened
                .update(0, &[], Some(&file), async { panic!() })
                .await
        );
        assert!(reopened.snapshot().is_empty());
        let empty = Index::default();
        empty.restore(0, Some(&file)).await;
        assert!(empty.snapshot().is_empty());
    }

    #[tokio::test]
    async fn clear_during_refresh_prevents_stale_publication() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("index.json");
        let index = Index::default();
        assert!(index.update(0, &[row(1)], Some(&file), mock_client()).await);
        let delayed = async {
            assert_eq!(index.batches().len(), 1);
            index.clear(Some(file.clone()));
            mock_client().await
        };
        assert!(!index.update(0, &[row(2)], Some(&file), delayed).await);
        assert!(index.snapshot().is_empty());
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn invalidation_survives_exit_before_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("index.json");
        let index = Index::default();
        assert!(index.update(0, &[row(1)], Some(&file), mock_client()).await);
        index.invalidate("new", Some(&file));
        let reopened = Index::default();
        reopened.restore(0, Some(&file)).await;
        assert!(reopened.state.lock().unwrap().dirty.contains("new"));
        assert!(
            reopened
                .update(0, &[row(1)], Some(&file), mock_client())
                .await
        );
        assert!(!file.with_extension("dirty").exists());
    }

    #[test]
    fn stale_list_cannot_restore_cleared_cache() {
        let cache = HistoryCache::default();
        let epoch = cache.list_generation(ID);
        cache.clear_agent(ID);
        assert!(!cache.store_if_current(ID, epoch, vec![row(1)]));
        assert!(cache.cached_list(ID).is_none());
    }

    #[test]
    fn usage_does_not_count_cached_input_twice() {
        let event = token_event(&json!({"info":{"role":"assistant","time":{"created":123},"model":{"modelId":"glm"},"tokens":{"total":19109,"input":18888,"output":221,"cache":{"read":2432}}}}),"project").unwrap();
        assert_eq!(event.input, 16456);
        assert_eq!(event.total_tokens(), 19109);
    }
    #[test]
    fn replay_merges_text_without_reasoning() {
        assert_eq!(
            searchable_text(&[
                json!({"info":{"role":"user"},"parts":[{"type":"text","text":"hi"}]}),
                json!({"info":{"role":"assistant"},"parts":[{"type":"reasoning","text":"hidden"},{"type":"text","text":"ok"}]}),
            ]),
            "hi\nok"
        );
        let r = replay(&[
            json!({"info":{"role":"user"},"parts":[{"type":"text","text":"hi"}]}),
            json!({"info":{"role":"assistant"},"parts":[{"type":"reasoning","text":"hidden"},{"type":"text","text":"ok"}]}),
        ]);
        assert_eq!(r["turns"][0]["reply"], "ok");
    }
}
