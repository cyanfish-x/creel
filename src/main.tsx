import { Icon } from "./Icon";
import { GitPanel } from "./GitPanel";
import { Reply } from "./Reply";
import { ModelPicker } from "./ModelPicker";
import { selectModel, type Catalog } from "./models";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";

import {
  eventQueue,
  chatHistory,
  newChatDraft,
  receive,
  type Agent,
  type Project,
  type Chat,
  type Event,
} from "./chat";

const names = { codex: "Codex", agy: "Antigravity" };
const agents = Object.keys(names) as Agent[];
const projectName = (p: Project) =>
  p.path.split(/[\\/]/).filter(Boolean).at(-1) || p.path;
// 只容忍缩放导致的亚像素误差，短对话滚到顶部也应能保持位置。
function atBottom(el: HTMLElement) {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= 1;
}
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

function App({ initial }: { initial: Project }) {
  const [chats, setChats] = useState(() => [blank(initial, "codex")]);
  const [active, setActive] = useState(chats[0].id);
  const [dark, setDark] = useState(localStorage.getItem("theme") === "dark");
  const [side, setSide] = useState(() => innerWidth > 800);
  const [dock, setDock] = useState(() => innerWidth > 1040 && isTauri());
  const gitDrafts = useRef(new Map<number, string>());
  const [search, setSearch] = useState("");
  const [menu, setMenu] = useState("");
  const [folded, setFolded] = useState<number[]>([]);
  const positions = useRef(new Map<string, number>());
  const stream = useRef<HTMLElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const [away, setAway] = useState(false);
  const selectedId = useRef(active);
  const follow = useRef(true);
  const current = chats.find((c) => c.id === active)!;
  const { agent, project, status, turns, draft } = current;
  const title = turns[0]?.question || "新建对话";
  const projects = [...new Set(chats.map((c) => c.project))];
  const native = isTauri();

  const { catalog, loading, problem } = current;
  const history = chatHistory(chats, search);
  const visible = search
    ? projects.filter((p) => history.some((c) => c.project === p))
    : projects;

  async function loadModels(model?: string) {
    const token = crypto.randomUUID();
    patch(active, (c) => ({ ...c, loading: token, problem: "" }));
    const update = (values: Partial<Chat>) =>
      patch(active, (c) =>
        c.loading === token ? { ...c, ...values, loading: undefined } : c,
      );
    try {
      const data =
        model && agent === "codex" && catalog
          ? selectModel(catalog, model, "")
          : selectModel(
              await invoke<Catalog>("models", {
                agent,
                project: project.id,
                model,
              }),
            );
      update({ catalog: data, retryModel: undefined });
    } catch (e) {
      update({ problem: String(e), retryModel: model });
    }
  }
  useEffect(() => {
    if (native && !catalog && !loading && !problem) void loadModels();
  }, [active, agent, project]);
  useLayoutEffect(() => {
    if (native) void invoke("theme", { dark }).catch(console.error);
  }, [dark]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.key === "Escape") setMenu(menu === "models" ? "strength" : "");
      if (e.ctrlKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        openNewChat();
      }
    }
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });
  useLayoutEffect(() => {
    const el = stream.current!;
    el.scrollTop = positions.current.get(active) ?? el.scrollHeight;
    follow.current = atBottom(el);
    setAway(!follow.current);
    const observer = new ResizeObserver(() => {
      if (follow.current) el.scrollTop = el.scrollHeight;
      else if (atBottom(el)) {
        follow.current = true;
        setAway(false);
      }
    });
    observer.observe(el);
    observer.observe(el.firstElementChild!);
    return () => observer.disconnect();
  }, [active]);
  useLayoutEffect(() => {
    const el = stream.current!;
    if (follow.current) el.scrollTop = el.scrollHeight;
  }, [active, turns]);
  function patch(id: string, update: (c: Chat) => Chat) {
    setChats((prev) => prev.map((c) => (c.id === id ? update(c) : c)));
  }
  function select(id: string) {
    if (atBottom(stream.current!)) positions.current.delete(active);
    else positions.current.set(active, stream.current!.scrollTop);
    if (innerWidth <= 800) setSide(false);
    setSearch("");
    selectedId.current = id;
    patch(id, (c) => ({ ...c, unread: false }));
    setActive(id);
    setMenu("");
    input.current?.focus();
  }
  function openNewChat() {
    openDraft(project);
  }
  function openDraft(target: Project, requestedAgent?: Agent) {
    const saved = newChatDraft(chats, target);
    const next = saved ?? (turns.length ? blank(target, requestedAgent ?? agent) : current);
    if (!saved && turns.length) setChats((prev) => [next, ...prev]);
    const nextAgent = requestedAgent ?? next.agent;
    if (next.project !== target || next.agent !== nextAgent)
      patch(next.id, (c) => ({
        ...c,
        project: target,
        agent: nextAgent,
        catalog: undefined,
        loading: undefined,
        problem: "",
        retryModel: undefined,
      }));
    setFolded((f) => f.filter((id) => id !== target.id));
    select(next.id);
  }
  function choose(a: Agent) {
    if (a !== agent) openDraft(project, a);
    setMenu("");
  }
  async function pick() {
    const p = await invoke<Project | null>("pick_folder");
    if (!p) return;
    const selected = projects.find((x) => x.path === p.path) ?? p;
    switchProject(selected);
  }
  function switchProject(selected: Project) {
    if (selected !== project) openDraft(selected);
  }
  function changeLevel(i: number) {
    if (catalog)
      patch(active, (c) => ({
        ...c,
        catalog: { ...catalog, effort: catalog.levels[i].value },
      }));
  }
  async function submit() {
    const params = { agent, project: project.id, chat: active };
    if (status) {
      patch(active, (c) => ({ ...c, status: "停止中" }));
      try {
        await invoke("stop", params);
      } catch (error) {
        const index = turns.length - 1;
        setChats((prev) =>
          receive(
            prev.map((c) =>
              c.id === active &&
              c.status === "停止中" &&
              c.turns.length === index + 1
                ? { ...c, status }
                : c,
            ),
            active,
            index,
            { notice: "停止请求失败 · " + String(error) },
          ),
        );
      }
      return;
    }
    if (!draft.trim() || !native || loading) return;
    follow.current = true;
    setAway(false);
    setMenu("");
    const index = turns.length;
    patch(active, (c) => ({
      ...c,
      status: "连接中",
      draft: "",
      turns: [
        ...c.turns,
        {
          started: Date.now(),
          question: draft,
          time: new Date().toTimeString().slice(0, 5),
          reply: "",
          notice: "",
        },
      ],
    }));
    const events = new Channel<Event>();
    const enqueue = eventQueue(
      (batch) => {
        const background = selectedId.current !== active;

        setChats((prev) =>
          batch.reduce(
            (list, event) =>
              receive(list, active, index, event, event.receivedAt, background),
            prev,
          ),
        );
      },
      () => selectedId.current !== active || document.hidden,
    );
    events.onmessage = enqueue;
    try {
      await invoke("send", {
        ...params,
        choice: { model: catalog?.model, effort: catalog?.effort },
        text: draft,
        events,
      });
    } catch (error) {
      enqueue({ finished: true, error: String(error) });
    }
  }
  return (
    <div className={dark ? "app dark" : "app"} onClick={() => setMenu("")}>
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
              <Icon name={dark ? "sun" : "moon"} />
            </button>
          </div>
          <button className="new" onClick={openNewChat}>
            <Icon name="plus" />
            新建对话<kbd className="push">Ctrl K</kbd>
          </button>
          <label className="search">
            <Icon name="search" />
            <input
              placeholder="搜索对话"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </label>
          <nav>
            <small>{visible.length ? "项目" : "未找到对话"}</small>
            {visible.map((p) => (
              <section key={p.id}>
                <button
                  className="folder"
                  title={p.path}
                  onClick={() =>
                    setFolded((f) =>
                      f.includes(p.id)
                        ? f.filter((x) => x !== p.id)
                        : [...f, p.id],
                    )
                  }
                >
                  <Icon name="folder" />
                  <span className="clip">{projectName(p)}</span>
                  <span className="push">
                    <Icon name={folded.includes(p.id) ? "right" : "down"} />
                  </span>
                </button>
                {(!folded.includes(p.id) || search) &&
                  history
                    .filter((c) => c.project === p)
                    .map((c) => (
                      <button
                        key={c.id}
                        className={
                          active === c.id ? "thread selected" : "thread"
                        }
                        onClick={() => select(c.id)}
                      >
                        <Icon name={c.agent} />
                        <span className="clip">
                          {c.turns[0].question}
                        </span>
                        <small className="push">
                          {c.status ||
                            (c.unread ? (
                              <span className="unread">
                                ● {c.turns.at(-1)?.outcome}
                              </span>
                            ) : (
                              c.turns.at(-1)?.time
                            ))}
                        </small>
                      </button>
                    ))}
              </section>
            ))}
          </nav>
          <footer>本地会话 · 仅本次运行</footer>
        </aside>
      )}
      {side && (
        <button
          className="scrim"
          aria-label="收起侧栏"
          onClick={() => setSide(false)}
        />
      )}
      <main>
        <header>
          <button title="切换侧栏" onClick={() => setSide(!side)}>
            <Icon name="panel" />
          </button>
          <span className="clip breadcrumb" title={project.path}>
            {projectName(project)}
          </span>
          <span className="slash">/</span>
          <strong className="clip">{title}</strong>
          <span className="push badge">{status || names[agent]}</span>
          <button title="新建对话" onClick={openNewChat}>
            <Icon name="plus" />
          </button>
          {!dock && <button className="flip" title="打开 Git 侧栏" onClick={() => setDock(true)}><Icon name="panel" /></button>}
        </header>
        <article
          ref={stream}
          onClickCapture={(e) => {
            if ((e.target as Element).closest("summary")) {
              follow.current = false;
              requestAnimationFrame(() => {
                if (selectedId.current !== active || !stream.current) return;
                follow.current = atBottom(stream.current);
                setAway(!follow.current);
              });
            }
          }}
          onScroll={(e) => {
            follow.current = atBottom(e.currentTarget);
            setAway(!follow.current);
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
                    <Icon name={a} />
                    {names[a]}
                  </button>
                ))}
              </div>
            )}
            {turns.map((t, i) => (
              <section key={`${active}-${i}`}>
                <div className="question">{t.question}</div>
                <strong className="by">
                  <Icon name={agent} />
                  {names[agent]}
                  <small>{t.time}</small>
                </strong>
                <Reply turn={t} status={i === turns.length - 1 ? status : ""} />
              </section>
            ))}
          </div>
        </article>
        <div className="wrap composer">
          {away && (
            <button
              className="jump"
              title="回到底部"
              onClick={() => {
                follow.current = true;
                stream.current!.scrollTop = stream.current!.scrollHeight;
                setAway(false);
              }}
            >
              <Icon name="down" />
            </button>
          )}
          <div className="context">
            <Icon name="screen" />
            此计算机
            <button
              title={project.path}
              onClick={(e) => {
                e.stopPropagation();
                setMenu(menu === "workspace" ? "" : "workspace");
              }}
            >
              <Icon name="folder" />
              <span className="clip">{projectName(project)}</span>
              <Icon name="down" />
            </button>
            {menu === "workspace" && (
              <div className="menu workspace">
                <small>
                  {turns.length ? "切换将新建独立对话" : "选择项目"}
                </small>
                {projects.map((p) => (
                  <button
                    key={p.id}
                    title={p.path}
                    onClick={() => switchProject(p)}
                  >
                    <Icon name="folder" />
                    <span className="clip">{projectName(p)}</span>
                  </button>
                ))}
                <button disabled={!native} onClick={pick}>
                  <Icon name="plus" />
                  打开文件夹
                </button>
              </div>
            )}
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
              {menu === "agent" && (
                <div className="menu">
                  {turns.length > 0 && <small>切换助手将新建对话</small>}
                  {agents.map((a) => (
                    <button key={a} onClick={() => choose(a)}>
                      <Icon name={a} />
                      {names[a]}
                    </button>
                  ))}
                </div>
              )}
              <button
                className="agent"
                title={names[agent]}
                onClick={(e) => {
                  e.stopPropagation();
                  setMenu(menu === "agent" ? "" : "agent");
                }}
              >
                <Icon name={agent} />
                {names[agent]} <Icon name="down" />
              </button>
              <ModelPicker
                chat={current}
                native={native}
                menu={menu}
                setMenu={setMenu}
                loadModels={loadModels}
                changeLevel={changeLevel}
              />
              <button
                className="send"
                disabled={
                  !native ||
                  status === "停止中" ||
                  (!status && (!!loading || !draft.trim()))
                }
                title={status ? "停止" : "发送"}
                onClick={submit}
              >
                <Icon name={status ? "stop" : "up"} />
              </button>
            </div>
          </div>
          <footer>
            {native
              ? problem
                ? catalog
                  ? "切换失败，保留原模型"
                  : "模型读取失败，将使用 CLI 默认值"
                : "权限请求默认拒绝"
              : "请在 Creel 桌面端发送消息"}
            <span className="push">Shift + Enter 换行</span>
          </footer>
        </div>
      </main>
      {dock && <GitPanel key={project.id} project={project.id} drafts={gitDrafts.current} activity={status} close={() => setDock(false)} />}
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
