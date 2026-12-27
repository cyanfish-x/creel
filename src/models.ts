import { makeCodedError } from "./errors";
import { en, type EffortLevelKey, type Strings } from "./locales/en";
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
  if (!models?.length) {
    throw makeCodedError("MODEL_NONE_AVAILABLE", "No models available.");
  }
  const m = id
    ? models.find((x) => x.value === id)
    : models.find((x) => x.default);
  if (!m) {
    throw makeCodedError(
      "MODEL_UNAVAILABLE",
      `Model unavailable: ${id}`,
      id,
    );
  }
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
export const levelName = (o?: Option, strings: Strings = en) => {
  if (!o) return undefined;
  const key = o.value as EffortLevelKey;
  if (Object.prototype.hasOwnProperty.call(strings.effortLevels, key)) {
    return strings.effortLevels[key];
  }
  return o.name ?? o.value;
};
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

// React 状态更新可能延后执行，不能依赖发起 IPC 时的 try/catch。
export function trySelectModel(...args: Parameters<typeof selectModel>) {
  try {
    return { catalog: selectModel(...args) };
  } catch (error) {
    return { error: String(error) };
  }
}
