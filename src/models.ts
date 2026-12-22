type Option = { value: string; name?: string };
type Model = Option & { default?: boolean; levels?: Option[]; effort?: string };
export type Catalog = {
  models: Model[];
  model: string;
  levels: Option[];
  effort?: string;
};
export function selectModel(
  data: Catalog,
  id = data.model,
  effort = data.effort,
): Catalog {
  const models = data.models;
  if (!models?.length) throw Error("没有可用模型");
  const m = id
    ? models.find((x) => x.value === id)
    : models.find((x) => x.default);
  if (!m) throw Error("当前模型不可用：" + id);
  const levels = m.levels ?? data.levels ?? [];
  return {
    models,
    model: m.value,
    levels,
    effort:
      levels.find((l) => l.value === effort)?.value ??
      levels.find((l) => l.value === m.effort)?.value ??
      levels[0]?.value,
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
