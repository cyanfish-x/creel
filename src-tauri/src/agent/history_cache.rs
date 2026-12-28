use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex as AsyncMutex;

const CACHE_FILE: &str = "sessions-cache.json";
const CACHE_VERSION: u32 = 3;
pub const MAX_REPLAY_CACHE: usize = 10;
const MAX_CODEX_SEARCH_CACHE: usize = 32;
const CODEX_SEARCH_TTL_MS: i64 = 30 * 1000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CachedAgyText {
    pub updated_at: i64,
    pub text: String,
}

#[derive(Default, Serialize, Deserialize)]
struct DiskHistoryCache {
    version: u32,
    lists: HashMap<String, Vec<Value>>,
    agy_texts: HashMap<String, CachedAgyText>,
}

#[derive(Clone)]
struct CachedReplay {
    agent: String,
    native_id: String,
    updated_at: i64,
    data: Value,
}

#[derive(Clone)]
struct CachedSearch {
    fetched_at: i64,
    items: Vec<Value>,
}

#[derive(Default)]
struct CacheState {
    list_generations: HashMap<String, u64>,
    lists: HashMap<String, Vec<Value>>,
    agy_texts: HashMap<String, CachedAgyText>,
    replays: VecDeque<CachedReplay>,
    codex_searches: VecDeque<(String, CachedSearch)>,
    inflight_lists: HashMap<String, Arc<AsyncMutex<()>>>,
}

#[derive(Clone, Default)]
pub struct HistoryCache {
    pub(crate) zcode_index: Arc<super::zcode::index::Index>,
    path: Option<PathBuf>,
    state: Arc<StdMutex<CacheState>>,
    write_lock: Arc<StdMutex<()>>,
}

impl HistoryCache {
    pub fn with_dir(cache_dir: PathBuf) -> Self {
        let file = cache_dir.join(CACHE_FILE);
        let disk = load_disk_cache(&file);
        Self {
            path: Some(file),
            zcode_index: Default::default(),
            state: Arc::new(StdMutex::new(CacheState {
                lists: disk.lists,
                agy_texts: disk.agy_texts,
                ..CacheState::default()
            })),
            write_lock: Arc::new(StdMutex::new(())),
        }
    }

    pub(crate) fn zcode_index_path(&self) -> Option<PathBuf> {
        self.path.as_ref().map(|p| p.with_file_name("zcode-index-v1.json"))
    }

    pub fn cached_list(&self, agent: &str) -> Option<Vec<Value>> {
        self.state.lock().unwrap().lists.get(agent).cloned()
    }

    pub fn list_generation(&self, agent: &str) -> u64 {
        self.state.lock().unwrap().list_generations.get(agent).copied().unwrap_or_default()
    }

    #[cfg(test)]
    pub fn store_list(&self, agent: &str, items: Vec<Value>) {
        self.store_if_current(agent, self.list_generation(agent), items);
    }

    pub fn store_if_current(&self, agent: &str, generation: u64, items: Vec<Value>) -> bool {
        let save_target = {
            let mut state = self.state.lock().unwrap();
            if state.list_generations.get(agent).copied().unwrap_or_default() != generation {
                return false;
            }
            state.lists.insert(agent.to_owned(), items);
            self.path.clone()
        };
        if let Some(path) = save_target {
            self.schedule_save(path);
        }
        true
    }

    pub fn list_lock(&self, agent: &str) -> Arc<AsyncMutex<()>> {
        let mut state = self.state.lock().unwrap();
        state
            .inflight_lists
            .entry(agent.to_owned())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub fn summary_updated_at(&self, agent: &str, native_id: &str) -> Option<i64> {
        let state = self.state.lock().unwrap();
        state
            .lists
            .get(agent)?
            .iter()
            .find(|item| item["nativeId"].as_str() == Some(native_id))
            .and_then(|item| item["updatedAt"].as_i64())
    }

    /// 返回当前列表中缺失或 `updatedAt` 已变化、需要重新索引正文的 Agy 会话。
    pub fn stale_agy_sessions(
        &self,
        summaries: &[Value],
        resolve_source: impl Fn(&Value) -> Option<String>,
    ) -> Vec<(String, String, Option<String>, i64)> {
        let state = self.state.lock().unwrap();
        summaries
            .iter()
            .filter_map(|s| {
                let id = s["nativeId"].as_str()?;
                let scwd = s["cwd"].as_str()?;
                let updated_at = s["updatedAt"].as_i64().unwrap_or(0);
                let fresh = state
                    .agy_texts
                    .get(id)
                    .is_some_and(|entry| entry.updated_at == updated_at);
                if fresh {
                    None
                } else {
                    Some((id.to_owned(), scwd.to_owned(), resolve_source(s), updated_at))
                }
            })
            .collect()
    }

    pub fn store_agy_texts(
        &self,
        fetched: HashMap<String, String>,
        updated_map: &HashMap<String, i64>,
        valid_ids: &HashSet<String>,
    ) {
        let save_target = {
            let mut state = self.state.lock().unwrap();
            let mut changed = false;
            for (id, text) in fetched {
                let updated_at = updated_map.get(&id).copied().unwrap_or(0);
                state
                    .agy_texts
                    .insert(id, CachedAgyText { updated_at, text });
                changed = true;
            }
            let before = state.agy_texts.len();
            if !valid_ids.is_empty() {
                state.agy_texts.retain(|id, _| valid_ids.contains(id));
            }
            if state.agy_texts.len() != before {
                changed = true;
            }
            if changed {
                self.path.clone()
            } else {
                None
            }
        };
        if let Some(path) = save_target {
            self.schedule_save(path);
        }
    }

    pub fn agy_text_map(&self) -> HashMap<String, String> {
        let state = self.state.lock().unwrap();
        state
            .agy_texts
            .iter()
            .map(|(k, v)| (k.clone(), v.text.clone()))
            .collect()
    }

    pub fn clear_text_cache(&self) {
        let save_target = {
            let mut state = self.state.lock().unwrap();
            if !state.agy_texts.is_empty() {
                state.agy_texts.clear();
                self.path.clone()
            } else {
                None
            }
        };
        if let Some(path) = save_target {
            self.schedule_save(path);
        }
    }

    pub fn remove_text_entry(&self, native_id: &str) {
        let save_target = {
            let mut state = self.state.lock().unwrap();
            if state.agy_texts.remove(native_id).is_some() {
                self.path.clone()
            } else {
                None
            }
        };
        if let Some(path) = save_target {
            self.schedule_save(path);
        }
    }

    pub fn clear_search_cache(&self) {
        self.state.lock().unwrap().codex_searches.clear();
    }

    pub fn clear_agent(&self, agent: &str) {
        let save_target = {
            let mut state = self.state.lock().unwrap();
            *state.list_generations.entry(agent.to_owned()).or_default() += 1;
            let changed = state.lists.remove(agent).is_some();
            state.replays.retain(|r| r.agent != agent);
            if changed {
                self.path.clone()
            } else {
                None
            }
        };
        if let Some(path) = save_target {
            self.schedule_save(path);
        }
        if let Some(adapter) = crate::adapters::registry().get(agent) {
            adapter.on_cache_cleared(self);
        }
    }

    pub fn invalidate_session(&self, agent: &str, native_id: &str) {
        {
            let mut state = self.state.lock().unwrap();
            state
                .replays
                .retain(|r| !(r.agent == agent && r.native_id == native_id));
        }
        if let Some(adapter) = crate::adapters::registry().get(agent) {
            adapter.on_session_invalidated(self, native_id);
        }
    }

    /// LRU 回放缓存命中时移到队尾；若 `updated_at` 不一致则视为过期并移除。
    pub fn get_replay(&self, agent: &str, native_id: &str, updated_at: i64) -> Option<Value> {
        let mut state = self.state.lock().unwrap();
        let pos = state
            .replays
            .iter()
            .position(|r| r.agent == agent && r.native_id == native_id)?;
        let entry = state.replays.remove(pos)?;
        if entry.updated_at == updated_at {
            let data = entry.data.clone();
            state.replays.push_back(entry);
            Some(data)
        } else {
            None
        }
    }

    pub fn put_replay(&self, agent: &str, native_id: &str, updated_at: i64, data: Value) {
        let mut state = self.state.lock().unwrap();
        state
            .replays
            .retain(|r| !(r.agent == agent && r.native_id == native_id));
        state.replays.push_back(CachedReplay {
            agent: agent.to_owned(),
            native_id: native_id.to_owned(),
            updated_at,
            data,
        });
        while state.replays.len() > MAX_REPLAY_CACHE {
            state.replays.pop_front();
        }
    }

    #[cfg(test)]
    pub fn replay_len(&self) -> usize {
        self.state.lock().unwrap().replays.len()
    }

    pub fn get_codex_search(&self, query: &str) -> Option<Vec<Value>> {
        let key = query.to_lowercase();
        let now = now_ms();
        let mut state = self.state.lock().unwrap();
        let pos = state.codex_searches.iter().position(|(k, _)| k == &key)?;
        let (k, entry) = state.codex_searches.remove(pos)?;
        if now.saturating_sub(entry.fetched_at) < CODEX_SEARCH_TTL_MS {
            let items = entry.items.clone();
            state.codex_searches.push_back((k, entry));
            Some(items)
        } else {
            None
        }
    }

    pub fn put_codex_search(&self, query: &str, items: Vec<Value>) {
        let key = query.to_lowercase();
        let now = now_ms();
        let mut state = self.state.lock().unwrap();
        state.codex_searches.retain(|(k, _)| k != &key);
        state.codex_searches.push_back((
            key,
            CachedSearch {
                fetched_at: now,
                items,
            },
        ));
        while state.codex_searches.len() > MAX_CODEX_SEARCH_CACHE {
            state.codex_searches.pop_front();
        }
    }

    fn schedule_save(&self, path: PathBuf) {
        let state = self.state.clone();
        let write_lock = self.write_lock.clone();
        tokio::task::spawn_blocking(move || {
            // 串行化落盘并读取最新快照，避免并发写同一个 .tmp 文件或旧快照覆盖新快照。
            let _guard = write_lock.lock().unwrap();
            let (lists, agy_texts) = {
                let s = state.lock().unwrap();
                (s.lists.clone(), s.agy_texts.clone())
            };
            let disk = DiskHistoryCache {
                version: CACHE_VERSION,
                lists,
                agy_texts,
            };
            save_disk_cache(&path, &disk);
        });
    }
}

fn load_disk_cache(path: &Path) -> DiskHistoryCache {
    let Ok(raw) = fs::read_to_string(path) else {
        return DiskHistoryCache::default();
    };
    let Ok(disk) = serde_json::from_str::<DiskHistoryCache>(&raw) else {
        return DiskHistoryCache::default();
    };
    if disk.version != CACHE_VERSION {
        return DiskHistoryCache::default();
    }
    disk
}

fn save_disk_cache(path: &Path, disk: &DiskHistoryCache) {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let Ok(json) = serde_json::to_vec(disk) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}
