/** M1 控制面全量快照。只有显式绑定操作可以切换会话或实例。 */
export type RuntimeBinding = { sessionId: string; generation: string };
export type RuntimeSnapshot = {
  binding: RuntimeBinding;
  revision: number;
  control: {
    foreground: string | null;
    requests: Record<string, "writing" | "awaitingTurn" | "accepted" | "rejected" | "unknown">;
    tasks: Record<string, {
      turnId: string;
      status: "running" | "completed" | "cancelled" | "failed" | "unknown";
    }>;
    approvals: Record<string, { turn: string } | { task: string }>;
    disconnected: boolean;
  };
};

export function latestControl(
  binding: RuntimeBinding,
  current: RuntimeSnapshot | undefined,
  incoming: RuntimeSnapshot,
) {
  const matches = (s: RuntimeSnapshot) =>
    s.binding.sessionId === binding.sessionId &&
    s.binding.generation === binding.generation;
  const prior = current && matches(current) ? current : undefined;
  if (!matches(incoming) || (prior && prior.revision >= incoming.revision))
    return prior;
  return incoming;
}
