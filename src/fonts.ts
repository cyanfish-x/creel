export const fontKey = "creel.fonts.v1";
export const families = ["system", "Microsoft YaHei UI", "Arial", "Georgia"] as const;
export const sizes = [12, 14, 16] as const;

export type Fonts = {
  family: typeof families[number];
  size: typeof sizes[number];
};

export function readFonts(raw: string | null): Fonts {
  try {
    const saved = JSON.parse(raw ?? "null");
    return {
      family: families.find(f => f === saved?.family) ?? "system",
      size: sizes.find(n => n === saved?.size) ?? 14,
    };
  } catch {
    return { family: "system", size: 14 };
  }
}
