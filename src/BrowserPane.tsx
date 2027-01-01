import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openBrowserTab, type BrowserTab, type DockContext, type DockState } from "./dock";
import { browserAddress, newerPage, type PageState } from "./browser";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import "./browser.css";

type Pages = Record<string, PageState>;
type Action = "navigate" | "refresh" | "back" | "forward" | "dev";
type Send = (tab: BrowserTab, action: Action, url?: string) => Promise<void>;

function measure(el: Element) {
  const r = el.getBoundingClientRect();
  const px = (n: number) => Math.round(n * devicePixelRatio);
  const x = px(Math.max(0, r.left)), y = px(Math.max(0, r.top));
  const w = px(Math.min(innerWidth, r.right)) - x;
  const h = px(Math.min(innerHeight, r.bottom)) - y;
  if (w <= 0 || h <= 0 || document.querySelector("dialog[open]")) return null;
  for (const menu of document.querySelectorAll('[role="dialog"], [role="menu"], [role="listbox"], .menu')) {
    if (menu.closest('[hidden], [aria-hidden="true"]') || !menu.checkVisibility({ opacityProperty: true })) continue;
    const m = menu.getBoundingClientRect();
    if (m.right > r.left && m.left < r.right && m.bottom > r.top && m.top < r.bottom) return null;
  }
  return [x,y,w,h];
}

export function useBrowserHost(state: DockState, setState: React.Dispatch<React.SetStateAction<DockState>>,
  ctx: DockContext, current: string | null) {
  const tabs = useMemo(() => state.tabs.filter((t): t is BrowserTab => t.kind === "browser"), [state.tabs]);
  const latest = useRef({ tabs, ctx, current });
  const [pages, setPages] = useState<Pages>({});
  const snapshots = useRef<Pages>({});
  const channel = useRef<ReturnType<typeof connection> | null>(null);

  useLayoutEffect(() => {
    latest.current = { tabs, ctx, current };
  });

  useLayoutEffect(() => {
    const host = crypto.randomUUID();
    let closed = false;
    function accept(p: PageState) {
      if (closed || p.host !== host || !latest.current.tabs.some(t => t.id === p.id)) return;
      if (!newerPage(snapshots.current[p.id], p)) return;
      snapshots.current = { ...snapshots.current, [p.id]: p };
      setPages(snapshots.current);
    }
    const listeners = Promise.all([
      listen<PageState>("browser-state", ({ payload }) => accept(payload)),
      listen<[string, string, number, string]>("browser-popup", ({payload: [key, id, generation, url]}) => {
        const { current, ctx } = latest.current;
        if (closed || key !== host || current !== id || snapshots.current[id]?.generation !== generation) return;
        setState(prev => prev.tabs.some(t => t.id === id && t.scopeKey === String(ctx.projectId))
          ? openBrowserTab(prev, ctx, url) : prev);
      }),
    ]);
    const link = connection(host, listeners, () => latest.current, () => snapshots.current, accept);
    channel.current = link;
    return () => {
      closed = true;
      link.sync({tabs: {}});
      listeners.then(stops => stops.forEach(stop => stop()));
    };
  }, [setState]);

  const members = useMemo(() => JSON.stringify(Object.fromEntries(
    tabs.map(t => [t.id, t.payload.projectId]),
  )), [tabs]);
  useLayoutEffect(() => {
    const ids = JSON.parse(members);
    const kept = Object.entries(snapshots.current).filter(([id]) => id in ids);
    if (kept.length !== Object.keys(snapshots.current).length) {
      snapshots.current = Object.fromEntries(kept);
      setPages(snapshots.current);
    }
    channel.current!.sync({ tabs: ids });
  }, [members]);

  const page = current ? pages[current] : undefined;
  useLayoutEffect(() => {
    const link = channel.current!;
    if (!page || page.crashed || page.error) {
      link.layout(null, null);
      return;
    }
    const el = document.getElementById(page.id);
    if (!el) return;
    const id = page.id;
    const viewport = el;
    let frame = 0;
    const update = () => {
      frame = 0;
      link.layout(id, measure(viewport));
      // ResizeObserver misses translation during dock and sidebar transitions.
      if (viewport.closest(".gitDock")?.getAnimations().length ||
          viewport.closest(".stageCard")?.getAnimations().length) schedule();
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    const resize = new ResizeObserver(schedule);
    resize.observe(viewport);
    const changes = new MutationObserver(schedule);
    changes.observe(document.body, {
      childList: true, subtree: true, attributes: true,
      attributeFilter: ["open", "hidden", "aria-hidden", "class", "style"],
    });
    const events = ["resize", "transitionrun", "transitionend", "transitioncancel", "animationend"];
    for (const event of events) window.addEventListener(event, schedule, true);
    update();
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      changes.disconnect();
      for (const event of events) window.removeEventListener(event, schedule, true);
    };
  }, [page?.id, page?.generation, page?.error, page?.crashed, current, members]);

  const send: Send = (tab, action, url) => channel.current!.send(tab, action, url);
  return { tabs, pages, send };
}

// One ordered stream per main document. Only adjacent layout frames may coalesce.
function connection(host: string, listeners: Promise<unknown>,
  latest: () => { tabs: BrowserTab[]; current: string | null }, pages: () => Pages, accept: (p: PageState) => void) {
  let sequence = 0;
  const call = async (data: object) => {
    const snapshot = await invoke<PageState | null>("browser", {request: {host, sequence: ++sequence, ...data}});
    if (snapshot) accept(snapshot);
  };
  let pending = listeners.then(() => call({ action: "attach" }));
  function enqueue(run: () => Promise<void>) {
    const result = pending.then(run);
    pending = result.catch(e => {
      if (e !== "blocked" && e !== "profile") console.error("Browser", e);
    });
    return result;
  }
  let last = "";
  let frame = 0;
  const navigation = new Map<string, number>();
  return {
    sync(data: object) {
      last = "";
      for (const id of navigation.keys()) {
        if (!latest().tabs.some(t => t.id === id)) {
          navigation.delete(id);
        }
      }
      enqueue(() => call(data));
    },
    layout(target: string | null, bounds: number[] | null) {
      const key = JSON.stringify([target,bounds]);
      if (key === last) return;
      last = key;
      const ticket = ++frame;
      enqueue(async () => {
        if (ticket === frame) await call({ target, bounds });
      });
    },
    send(tab: BrowserTab, action: Action, url?: string) {
      const target = tab.id;
      const ticket = (navigation.get(target) ?? 0) + 1;
      if (action === "navigate") navigation.set(target, ticket);
      return enqueue(async () => {
        if (!latest().tabs.some(t => t.id === target)) return;
        if (action === "navigate" && ticket !== navigation.get(target)) return;
        const page = pages()[target];
        const generation = page?.generation ?? 0;
        await call({ target, action, url, project: tab.payload.projectId, generation });
      });
    },
  };
}

export function BrowserPane({ tab, active, page, send }: {
  tab: BrowserTab; active: boolean; page?: PageState; send: Send;
}) {
  const s = useStrings().dock.browser;
  const input = useRef<HTMLInputElement>(null);
  const [draft, setDraft] = useState<string>();
  const [problem, setProblem] = useState<"invalid" | "blocked" | "unavailable" | "profile">();
  const committed = page?.loading || page?.error ? page.requested : page?.url || page?.requested || "";
  function act(action: Action, value?: string) {
    const url = value === undefined ? undefined : browserAddress(value);
    if (action === "navigate" && !url) return setProblem("invalid");
    setProblem(undefined);
    send(tab, action, url).then(() => {
      if (value !== undefined) setDraft(d => d === value ? undefined : d);
    }).catch(e => setProblem(e === "blocked" || e === "profile" ? e : "unavailable"));
  }
  useEffect(() => {
    if (tab.payload.initialUrl) act("navigate", tab.payload.initialUrl);
  }, []);
  useEffect(() => {
    if (active && !page && !tab.payload.initialUrl) input.current?.focus();
  }, [active]);

  function button(action: Exclude<Action, "navigate">, enabled?: boolean) {
    return <button type="button" title={s[action]} aria-label={s[action]} disabled={!enabled}
      onClick={() => action === "refresh" && page?.error ? act("navigate", committed) : act(action)}>
      <Icon name={action} />
    </button>;
  }
  return <>
    <form className="webBar" aria-busy={!!page?.loading} onSubmit={e => {e.preventDefault(); act("navigate", draft ?? committed);}}>
      {button("back", page?.back && !page.crashed)}
      {button("forward", page?.forward && !page.crashed)}
      {button("refresh", !!committed && page?.error !== "blocked")}
      <input ref={input} autoComplete="off" spellCheck={false} aria-label={s.address} placeholder={s.placeholder}
        value={draft ?? committed} onChange={e => {setDraft(e.target.value); setProblem(undefined);}}
        onKeyDown={e => {
          if (e.key === "Escape") {e.stopPropagation(); setDraft(undefined); setProblem(undefined); input.current?.blur();}
        }} />
      {button("dev", !!page && !page.error)}
    </form>
    {problem && <div className="webProblem" role="alert">{s[problem]}</div>}
    <div className="webViewport" id={tab.id}>
      {page?.error ? <div className="webEmpty" role="alert">
        <Icon name="screen" /><strong>{s[page.error]}</strong>
        {page.error === "failed" && <span>{s.check}</span>}
        {page.error === "blocked"
          ? <button onClick={() => { input.current?.focus(); input.current?.select(); }}>{s.address}</button>
          : <button onClick={() => act("navigate", committed)}>{s.retry}</button>}
      </div> : page?.loading ? <div className="webEmpty" role="status">{s.loading}</div> :
        !page && <div className="webEmpty">
          <Icon name="globe" /><strong>{s.open}</strong><span>{s.hint}</span>
          <button onClick={() => act("navigate", "localhost:5173")}>localhost:5173 <Icon name="right" /></button>
        </div>}
    </div>
  </>;
}
