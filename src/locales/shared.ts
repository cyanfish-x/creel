export function agentLabel(arg?: string): string {
  if (!arg) return "CLI";
  const lower = arg.toLowerCase();
  if (lower === "codex") return "Codex";
  if (lower === "agy" || lower === "antigravity") return "Antigravity";
  return arg;
}
