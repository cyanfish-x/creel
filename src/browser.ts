export type PageState = {
  host: string;
  id: string;
  generation: number;
  revision: number;
  requested: string;
  url: string;
  title: string;
  back: boolean;
  forward: boolean;
  loading: boolean;
  crashed: boolean;
  error: "" | "failed" | "blocked" | "crashed";
};

export function newerPage(prev: PageState | undefined, next: PageState) {
  return !prev || next.generation > prev.generation ||
    (next.generation === prev.generation && next.revision > prev.revision);
}

export function browserAddress(input: string) {
  const raw = input.trim();
  if (!raw) return "";
  try {
    const local = /^(?:localhost|127\.0\.0\.1|\[::1\])(?:[:/?#]|$)/i.test(raw);
    const explicit = /^[a-z][\w+.-]*:/i.test(raw) && !/^[^/:]+:\d+(?:[/?#]|$)/.test(raw);
    return new URL(explicit ? raw : (local ? "http://" : "https://") + raw).href;
  } catch {
    return "";
  }
}
