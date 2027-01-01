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
    const explicit = /^[a-z][\w+.-]*:/i.test(raw) && !/^[^/:]+:\d+(?:[/?#]|$)/.test(raw);
    if (explicit) return new URL(raw).href;

    const authority = raw.split(/[/?#]/, 1)[0];
    const singleWord = !/[.:/]/.test(raw) && !/^localhost$/i.test(authority);
    if (/\s/.test(authority) || singleWord) {
      return "https://www.bing.com/search?q=" + encodeURIComponent(raw);
    }

    const url = new URL("https://" + raw);
    const host = url.hostname;
    const local = !host.includes(".") || host.endsWith(".localhost") ||
      /^(?:127|10|192\.168|172\.(?:1[6-9]|2\d|3[01]))\./.test(host);
    return local ? new URL("http://" + raw).href : url.href;
  } catch {
    return "";
  }
}
