type Fetch = () => Promise<void>;
const pending = new Map<string, Promise<void>>();
const last = new Map<string, number>();

function start(root: string, run: Fetch) {
  const task = Promise.resolve().then(run).finally(() => {
    pending.delete(root);
    last.set(root, performance.now());
  });
  pending.set(root, task);
  return task;
}

export async function fetchIfDue(root: string, run: Fetch) {
  const active = pending.get(root);
  const previous = last.get(root);
  if (!active && previous !== undefined && performance.now() - previous < 300_000) return false;
  try {
    await (active ?? start(root, run));
    return true;
  } catch {
    // 离线或认证失败也按正常间隔重试，保留已有状态。
    return false;
  }
}

export async function manualFetch(root: string, run: Fetch) {
  const active = pending.get(root);
  if (active) {
    try { return await active; } catch { /* 后台认证失败时允许手动重试 */ }
  }
  return pending.get(root) ?? start(root, run);
}
