use super::{Repo, Result, Shared};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{path::Path, sync::Mutex, time::Duration};
use tauri::ipc::Channel;

struct Subscription {
    _watcher: RecommendedWatcher,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn relevant(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root.join(".git")) else {
        return true;
    };
    !["objects", "logs", "modules", "worktrees"]
        .iter()
        .any(|name| relative.starts_with(name))
        && relative.extension().is_none_or(|ext| ext != "lock")
}

static CURRENT: Mutex<Option<Subscription>> = Mutex::new(None);

#[tauri::command]
pub fn git_unwatch() {
    CURRENT.lock().unwrap().take();
}

// The dock has one active Git tab. The client serializes replacements and teardown.
#[tauri::command]
pub async fn git_watch(
    state: tauri::State<'_, Shared>,
    project: usize,
    changes: Channel<()>,
) -> Result<()> {
    let dir = state
        .lock()
        .unwrap()
        .folders
        .get(project)
        .ok_or("Project not found")?
        .clone();
    let repo = Repo::open(dir).await?;
    let common = repo
        .git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .await?;
    let common = std::path::PathBuf::from(common.trim_end_matches(['\r', '\n']));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let watcher = tauri::async_runtime::spawn_blocking(move || -> notify::Result<_> {
        let root = repo.root.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                if let Ok(event) = result {
                    if matches!(event.kind, EventKind::Access(_))
                        || (!event.need_rescan()
                            && !event.paths.is_empty()
                            && !event.paths.iter().any(|p| relevant(&root, p)))
                    {
                        return;
                    }
                }
                let _ = tx.try_send(());
            })?;
        watcher.watch(&repo.root, RecursiveMode::Recursive)?;
        if !repo.git_dir.starts_with(&repo.root) {
            watcher.watch(&repo.git_dir, RecursiveMode::Recursive)?;
        }
        if common != repo.git_dir && !common.starts_with(&repo.root) {
            watcher.watch(&common, RecursiveMode::NonRecursive)?;
            watcher.watch(&common.join("refs"), RecursiveMode::Recursive)?;
        }
        Ok(watcher)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let task = tauri::async_runtime::spawn(async move {
        while rx.recv().await.is_some() {
            // Bound both the queue and latency during continuous writes.
            tokio::time::sleep(Duration::from_millis(500)).await;
            let _ = rx.try_recv();
            if changes.send(()).is_err() {
                break;
            }
        }
    });
    *CURRENT.lock().unwrap() = Some(Subscription {
        _watcher: watcher,
        task,
    });
    Ok(())
}
