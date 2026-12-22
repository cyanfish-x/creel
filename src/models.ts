import type { SlashCommand } from "./slashCommand";

type Option = { value: string; name?: string };
export type ModeOption = Option & {
  description?: string;
  tone?: "danger" | string;
};
type Model = Option & { default?: boolean; levels?: Option[]; effort?: string };
export type Catalog = {
  models: Model[];
  model: string;
  levels: Option[];
  effort?: string;
  modes?: ModeOption[];
  mode?: string;
  commands?: SlashCommand[];
  stale?: boolean;
};
export function selectModel(
  data: Catalog,
  id = data.model,
  effort = data.effort,
  mode = data.mode,
): Catalog {
  const models = data.models;
  if (!models?.length) throw Error("没有可用模型");
  const m = id
    ? models.find((x) => x.value === id)
    : models.find((x) => x.default);
  if (!m) throw Error("当前模型不可用：" + id);
  const levels = m.levels ?? data.levels ?? [];
  const modes = data.modes ?? [];
  return {
    models,
    model: m.value,
    levels,
    effort:
      levels.find((l) => l.value === effort)?.value ??
      levels.find((l) => l.value === m.effort)?.value ??
      levels[0]?.value,
    modes: modes.length ? modes : undefined,
    mode: modes.find((x) => x.value === mode)?.value ?? modes[0]?.value,
    commands: data.commands,
  };
}
const labels: Record<string, string> = {
  none: "无",
  minimal: "极低",
  low: "低",
  medium: "中",
  high: "高",
  xhigh: "超高",
  max: "最大",
  ultra: "极限",
  persistent: "持续",
};
export const levelName = (o?: Option) =>
  o && (labels[o.value] ?? o.name ?? o.value);
export function resolveMode(
  modes: ModeOption[] | undefined,
  prev?: string,
  fallback?: string,
) {
  if (!modes?.length) return undefined;
  if (prev && modes.some((m) => m.value === prev)) return prev;
  if (prev === "full" && modes.some((m) => m.value === "turbo")) return "turbo";
  if (prev === "turbo" && modes.some((m) => m.value === "full")) return "full";
  if (
    prev &&
    ["read-only", "on-request", "auto"].includes(prev) &&
    modes.some((m) => m.value === "ask")
  )
    return "ask";
  if (prev === "ask" && modes.some((m) => m.value === "on-request"))
    return "on-request";
  return modes.find((m) => m.value === fallback)?.value ?? modes[0].value;
}
