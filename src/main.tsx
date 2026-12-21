import { useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";

type Agent = "codex" | "agy";
type Project = { id: number; path: string };
type Turn = { question: string; reply: string; notice: string };
type Chat = {
  id: string;
  project: Project;
  agent: Agent;
  turns: Turn[];
  draft: string;
  status: string;
};
type Event = { delta?: string; notice?: string };

const names = { codex: "Codex", agy: "Antigravity" };
const agents = Object.keys(names) as Agent[];
const projectName = (p: Project) =>
  p.path.split(/[\\/]/).filter(Boolean).at(-1) || p.path;
function blank(project: Project, agent: Agent): Chat {
  return {
    project,
    agent,
    id: crypto.randomUUID(),
    turns: [],
    draft: "",
    status: "",
  };
}

function Brand({ agent }: { agent: Agent }) {
  return (
    <span className={agent} aria-hidden>
      {agent === "agy" ? "✦" : "◉"}
    </span>
  );
}

function App({ initial }: { initial: Project }) {
  const [chats, setChats] = useState(() => [blank(initial, "codex")]);
  const [active, setActive] = useState(chats[0].id);
  const [dark, setDark] = useState(localStorage.getItem("theme") === "dark");
  const [side, setSide] = useState(true);
  const [search, setSearch] = useState("");
  const [menu, setMenu] = useState(false);
  const stream = useRef<HTMLElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const follow = useRef(true);
  const current = chats.find((c) => c.id === active)!;
  const { agent, project, status, turns, draft } = current;
  const title = turns[0]?.question || "新建对话";
  const projects = [...new Set(chats.map((c) => c.project))];
  const native = isTauri();

  useLayoutEffect(() => {
    const el = stream.current!;
    if (follow.current) el.scrollTop = el.scrollHeight;
  }, [active, turns]);
  function patch(id: string, update: (c: Chat) => Chat) {
    setChats((prev) => prev.map((c) => (c.id === id ? update(c) : c)));
  }
  function select(id: string) {
    follow.current = true;
    setActive(id);
    setMenu(false);
    input.current?.focus();
  }
  function create(p = project, a = agent) {
    const c = blank(p, a);
    setChats((prev) => [c, ...prev]);
    setSearch("");
    select(c.id);
  }
  function choose(a: Agent) {
    if (turns.length && a !== agent) create(project, a);
    else patch(active, (c) => ({ ...c, agent: a }));
    setMenu(false);
  }
  async function pick() {
    const p = await invoke<Project | null>("pick_folder");
    if (!p) return;
    const selected = projects.find((x) => x.path === p.path) ?? p;
    if (turns.length) create(selected);
    else patch(active, (c) => ({ ...c, project: selected }));
  }
  function changeTurn(id: string, index: number, update: (t: Turn) => Turn) {
    patch(id, (c) => ({
      ...c,
      turns: c.turns.map((t, i) => (i === index ? update(t) : t)),
    }));
  }
  async function submit() {
    const params = { agent, project: project.id, chat: active };
    if (status) {
      patch(active, (c) => ({ ...c, status: "停止中" }));
      await invoke("stop", params);
      return;
    }
    if (!draft.trim() || !native) return;
    follow.current = true;
    const index = turns.length;
    patch(active, (c) => ({
      ...c,
      status: "连接中",
      draft: "",
      turns: [...c.turns, { question: draft, reply: "", notice: "" }],
    }));
    const events = new Channel<Event>();
    events.onmessage = (event) => {
      if (event.notice === "生成中") {
        patch(active, (c) => ({
          ...c,
          status: c.status === "连接中" ? "生成中" : c.status,
        }));
      } else
        changeTurn(active, index, (t) => ({
          ...t,
          reply: t.reply + (event.delta ?? ""),
          notice: event.notice ?? t.notice,
        }));
    };
    try {
      await invoke("send", { ...params, text: draft, events });
    } catch (error) {
      changeTurn(active, index, (t) => ({
        ...t,
        notice: [t.notice, String(error)].filter(Boolean).join(" · "),
      }));
    } finally {
      patch(active, (c) => ({ ...c, status: "" }));
    }
  }
  return (
    <div className={dark ? "app dark" : "app"} onClick={() => setMenu(false)}>
      {side && (
        <aside>
          <div className="brand">
            <img src={logo} width="29" alt="" />
            Creel
            <button
              className="push"
              title="切换主题"
              onClick={() => {
                localStorage.setItem("theme", dark ? "light" : "dark");
                setDark(!dark);
              }}
            >
              {dark ? "☀" : "☾"}
            </button>
          </div>
          <button className="new" onClick={() => create()}>
            ＋　新建对话
          </button>
          <input
            placeholder="搜索对话"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <nav>
            {projects.map((p) => (
              <section key={p.id}>
                <h4 title={p.path}>{projectName(p)}</h4>
                {chats
                  .filter(
                    (c) =>
                      c.project === p &&
                      (c.turns[0]?.question ?? "新建对话").includes(search),
                  )
                  .map((c) => (
                    <button
                      key={c.id}
                      className={active === c.id ? "selected" : ""}
                      onClick={() => select(c.id)}
                    >
                      <Brand agent={c.agent} />
                      <span className="clip">
                        {c.turns[0]?.question || "新建对话"}
                      </span>
                      {c.status && <small className="push">{c.status}</small>}
                    </button>
                  ))}
              </section>
            ))}
          </nav>
          <footer>本地会话 · 仅本次运行</footer>
        </aside>
      )}
      <main>
        <header>
          <button title="切换侧栏" onClick={() => setSide(!side)}>
            ◫
          </button>
          <span title={project.path}>{projectName(project)}</span> /{" "}
          <strong className="clip">{title}</strong>
          <span className="push">{status || names[agent]}</span>
        </header>
        <article
          ref={stream}
          onScroll={(e) => {
            const el = e.currentTarget;
            follow.current =
              el.scrollHeight - el.scrollTop - el.clientHeight < 60;
          }}
        >
          <div className="wrap">
            {!turns.length && (
              <div className="empty">
                <img src={logo} width="44" alt="" />
                <h2>选择对话助手</h2>
                {agents.map((a) => (
                  <button
                    key={a}
                    className={a === agent ? "selected" : ""}
                    onClick={() => choose(a)}
                  >
                    <Brand agent={a} />
                    {names[a]}
                  </button>
                ))}
              </div>
            )}
            {turns.map((t, i) => (
              <section key={i}>
                <div className="question">{t.question}</div>
                <strong>
                  <Brand agent={agent} /> {names[agent]}
                </strong>
                <div className="reply">{t.reply}</div>
                {t.notice && <div className="error">{t.notice}</div>}
                {i === turns.length - 1 && status && <small>{status}…</small>}
              </section>
            ))}
          </div>
        </article>
        <div className="wrap composer">
          <div className="context">
            此计算机　│{" "}
            <button disabled={!native} title={project.path} onClick={pick}>
              <span className="clip">{projectName(project)}</span>⌄
            </button>
          </div>
          <div className="box">
            <textarea
              ref={input}
              autoFocus
              placeholder={"给 " + names[agent] + " 发送消息…"}
              value={draft}
              onChange={(e) =>
                patch(active, (c) => ({ ...c, draft: e.target.value }))
              }
              onKeyDown={(e) => {
                if (
                  e.key === "Enter" &&
                  !e.shiftKey &&
                  !e.nativeEvent.isComposing
                ) {
                  e.preventDefault();
                  if (!status) void submit();
                }
              }}
            />
            <div className="row">
              {menu && (
                <div className="menu">
                  {turns.length > 0 && <small>切换助手将新建对话</small>}
                  {agents.map((a) => (
                    <button key={a} onClick={() => choose(a)}>
                      <Brand agent={a} />
                      {names[a]}
                    </button>
                  ))}
                </div>
              )}
              <button
                className="agent"
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(!menu);
                }}
              >
                <Brand agent={agent} />
                {names[agent]} ⌄
              </button>
              <small className="push">原生默认模型</small>
              <button
                className="send"
                disabled={
                  !native || status === "停止中" || (!status && !draft.trim())
                }
                title={status ? "停止" : "发送"}
                onClick={submit}
              >
                {status ? "■" : "↑"}
              </button>
            </div>
          </div>
          <footer>
            {native ? "权限请求默认拒绝" : "请在 Creel 桌面端发送消息"}
            <span className="push">Shift + Enter 换行</span>
          </footer>
        </div>
      </main>
    </div>
  );
}

import logo from "./logo.svg";
const root = createRoot(document.getElementById("root")!);
async function start() {
  const path = isTauri()
    ? await invoke<string>("initial_folder")
    : "浏览器预览";
  root.render(<App initial={{ id: 0, path }} />);
}
start().catch((e) => root.render(<p>{String(e)}</p>));
