import {
  Children,
  createContext,
  memo,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import Markdown, { type Components } from "react-markdown";
import gfm from "remark-gfm";
import remend from "remend";
import { running, type Activity, type Approval, type Turn } from "./chat";
import { baseName } from "./fs";
import { resolveInlineFileRef, splitMentions } from "./fileRef";
import { Icon } from "./Icon";

type OpenFileFn = (path: string, line?: number) => void;

const InPreContext = createContext(false);

function renderMentions(
  children: ReactNode,
  projectPath?: string,
  onOpenFile?: OpenFileFn,
): ReactNode {
  if (!onOpenFile) return children;
  return Children.map(children, (child) => {
    if (typeof child !== "string" || !child.includes("@")) return child;
    const parts = splitMentions(child, projectPath);
    if (parts.length === 1 && typeof parts[0] === "string") return child;
    return parts.map((part, i) => {
      if (typeof part === "string") return part;
      const label = part.ref.line
        ? `${baseName(part.ref.path)}:${part.ref.line}`
        : baseName(part.ref.path);
      return (
        <button
          key={i}
          type="button"
          className="mentionPill"
          title={`${part.ref.path}${part.ref.line ? `:${part.ref.line}` : ""}（点击预览）`}
          onClick={() => onOpenFile(part.ref.path, part.ref.line)}
        >
          <Icon name="file" />
          <span className="mentionPillText">{label}</span>
        </button>
      );
    });
  });
}

function InlineCode({
  children,
  className,
  projectPath,
  onOpenFile,
}: {
  children?: ReactNode;
  className?: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  const inPre = useContext(InPreContext);
  if (
    !inPre &&
    !className &&
    onOpenFile &&
    typeof children === "string" &&
    !children.includes("\n")
  ) {
    const ref = resolveInlineFileRef(children, projectPath, { strict: true });
    if (ref) {
      return (
        <button
          type="button"
          className="inlineFileCode"
          title={`${ref.path}${ref.line ? `:${ref.line}` : ""}（点击预览）`}
          onClick={() => onOpenFile(ref.path, ref.line)}
        >
          {children}
        </button>
      );
    }
  }
  return <code className={className}>{children}</code>;
}

export const TextBlock = memo(function TextBlock({
  text,
  projectPath,
  onOpenFile,
}: {
  text: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  const components = useMemo<Components>(
    () => ({
      img: ({ alt }) => <span>{alt}</span>,
      a: ({ href, children }) => {
        if (onOpenFile && href) {
          const ref = resolveInlineFileRef(href, projectPath, {
            strict: false,
          });
          if (ref) {
            return (
              <button
                type="button"
                className="fileRefLink"
                title={`${ref.path}${ref.line ? `:${ref.line}` : ""}（点击预览）`}
                onClick={() => onOpenFile(ref.path, ref.line)}
              >
                {children}
              </button>
            );
          }
        }
        return <span>{children}</span>;
      },
      pre: ({ children }) => (
        <InPreContext.Provider value={true}>
          <pre>{children}</pre>
        </InPreContext.Provider>
      ),
      code: ({ className, children }) => (
        <InlineCode
          className={className}
          projectPath={projectPath}
          onOpenFile={onOpenFile}
        >
          {children}
        </InlineCode>
      ),
      p: ({ children }) => (
        <p>{renderMentions(children, projectPath, onOpenFile)}</p>
      ),
      li: ({ children }) => (
        <li>{renderMentions(children, projectPath, onOpenFile)}</li>
      ),
      td: ({ children, style }) => (
        <td style={style}>
          {renderMentions(children, projectPath, onOpenFile)}
        </td>
      ),
      th: ({ children, style }) => (
        <th style={style}>
          {renderMentions(children, projectPath, onOpenFile)}
        </th>
      ),
      strong: ({ children }) => (
        <strong>{renderMentions(children, projectPath, onOpenFile)}</strong>
      ),
      em: ({ children }) => (
        <em>{renderMentions(children, projectPath, onOpenFile)}</em>
      ),
      blockquote: ({ children }) => (
        <blockquote>
          {renderMentions(children, projectPath, onOpenFile)}
        </blockquote>
      ),
      table: ({ children }) => (
        <div className="table">
          <table>{children}</table>
        </div>
      ),
    }),
    [projectPath, onOpenFile],
  );
  return (
    <Markdown remarkPlugins={[gfm]} skipHtml components={components}>
      {text}
    </Markdown>
  );
});

// 流式阶段缓存已闭合段落。结束后整篇解析，恢复跨段引用。
export function pieces(text: string) {
  const parts: string[] = [];
  let start = 0,
    fence = "";
  for (const m of text.matchAll(/^ {0,3}(`{3,}|~{3,})[^\n]*|\n\n+/gm)) {
    if (m[1]) {
      if (!fence) {
        if (m.index > start && text.slice(m.index - 2, m.index) === "\n\n") {
          parts.push(text.slice(start, m.index));
          start = m.index;
        }
        fence = m[1];
      } else if (
        m[1].startsWith(fence) &&
        !m[0].trim().slice(m[1].length).trim()
      )
        fence = "";
    } else if (!fence && m.index - start >= 500) {
      const end = m.index + m[0].length;
      if (/^\S/.test(text.slice(end, end + 1))) {
        parts.push(text.slice(start, end));
        start = end;
      }
    }
  }
  let tail = text.slice(start);
  if (!fence) {
    tail = tail.replace(
      /(^|\n)\|[^\n]*(?:\n\|[ :|-]*)?\n?$/,
      (line, _sep, offset) => {
        const prev = tail.slice(0, offset).split("\n").at(-1);
        return prev?.startsWith("|") ||
          /\n\|(?: *:?-+:? *\|)+$/.test(line.trim())
          ? line
          : "";
      },
    );
    tail = remend(
      tail.replace(/(?:^|\n)(?:#{1,6}|`{1,3})$|(?:^|\s)\*{1,2}$/g, ""),
      { linkMode: "text-only" },
    );
  }
  parts.push(tail);
  return parts;
}
const states: Record<string, string> = {
  pending: "等待中",
  in_progress: "执行中",
  completed: "已完成",
  failed: "失败",
  declined: "已拒绝",
  stopped: "已停止",
  unknown: "未确认",
};
function elapsed(ms: number) {
  if (ms < 1000) return "不足 1 秒";
  const seconds = Math.max(0, Math.floor(ms / 1000));
  return seconds >= 60
    ? Math.floor(seconds / 60) + " 分 " + (seconds % 60) + " 秒"
    : seconds + " 秒";
}
function Clock({ start, end }: { start: number; end?: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (end != null) return;
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [end]);
  return <span>{elapsed((end ?? now) - start)}</span>;
}
const Operation = memo(function Operation({ item }: { item: Activity }) {
  return (
    <details>
      <summary className={item.status === "failed" ? "error" : ""}>
        <Icon name="term" />
        <span className="clip" title={item.label}>
          {item.label || "工具调用"}
        </span>
        <span>{states[item.status ?? ""] ?? item.status}</span>
        {item.duration != null ? (
          <span>{elapsed(item.duration)}</span>
        ) : running(item) && item.start != null ? (
          <Clock start={item.start} />
        ) : null}
        {item.exit != null && <span>退出码 {item.exit}</span>}
        <Icon name="right" />
      </summary>
      {(item.command || item.detail) && (
        <pre>{[item.command, item.detail].filter(Boolean).join("\n")}</pre>
      )}
    </details>
  );
});
const ApprovalCard = memo(function ApprovalCard({
  approval,
  onApprove,
}: {
  approval: Approval;
  onApprove?: (approvalId: string, optionId: string) => Promise<void> | void;
}) {
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const resolved = !!approval.outcome;
  const disabled = resolved || submitting || !onApprove;
  return (
    <div className={resolved ? "approval resolved" : "approval"}>
      <div className="approval-head">
        <strong>{approval.title}</strong>
        {resolved && (
          <span className={`approval-badge ${approval.outcome}`}>
            {approval.selectedLabel ?? approval.outcome}
          </span>
        )}
      </div>
      {approval.detail && (
        <pre className="approval-detail">
          <code>{approval.detail}</code>
        </pre>
      )}
      {error && <div className="error approval-error">{error}</div>}
      {!resolved && (
        <div className="approval-actions">
          {approval.options.map((opt) => (
            <button
              key={opt.id}
              type="button"
              className={opt.tone === "allow" ? "yes" : ""}
              disabled={disabled}
              onClick={() => {
                setError("");
                setSubmitting(true);
                Promise.resolve(onApprove?.(approval.id, opt.id)).catch(
                  (err) => {
                    setSubmitting(false);
                    setError(`提交审批失败：${String(err)}`);
                  },
                );
              }}
            >
              {opt.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
});
function timeline(blocks: (string | Activity)[]) {
  const groups: (string | Activity[])[] = [];
  for (const b of blocks) {
    if (typeof b === "string") {
      if (b) groups.push(b);
      continue;
    }
    if (b.kind === "approval") {
      groups.push([b]);
      continue;
    }
    const last = groups.at(-1);
    if (
      Array.isArray(last) &&
      b.kind &&
      last[0].kind === b.kind &&
      (last[0].label === b.label ||
        ["commandExecution", "read", "search", "edit"].includes(b.kind))
    )
      last.push(b);
    else groups.push([b]);
  }
  return groups;
}
// 长围栏增长时直接展示纯文本，闭合后交回 Markdown 解析器。
function GrowingBlock({
  text,
  projectPath,
  onOpenFile,
}: {
  text: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  const open = /^(`{3,}|~{3,})[^\n]*\n/.exec(text);
  if (open) {
    const body = text.slice(open[0].length);
    if (
      !new RegExp(
        "^ {0,3}" + open[1][0] + "{" + open[1].length + ",}\\s*$",
        "m",
      ).test(body)
    )
      return (
        <pre>
          <code>{body}</code>
        </pre>
      );
  }
  return (
    <TextBlock
      text={text}
      projectPath={projectPath}
      onOpenFile={onOpenFile}
    />
  );
}
const Message = memo(function Message({
  text,
  live,
  projectPath,
  onOpenFile,
}: {
  text: string;
  live: boolean;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  return (
    <>
      {(live ? pieces(text) : [text]).map((part, i) =>
        live ? (
          <GrowingBlock
            key={i}
            text={part}
            projectPath={projectPath}
            onOpenFile={onOpenFile}
          />
        ) : (
          <TextBlock
            key={i}
            text={part}
            projectPath={projectPath}
            onOpenFile={onOpenFile}
          />
        ),
      )}
    </>
  );
});
export const Reply = memo(function Reply({
  turn,
  status = "",
  onApprove,
  projectPath,
  onOpenFile,
}: {
  turn: Turn;
  status?: string;
  onApprove?: (approvalId: string, optionId: string) => Promise<void> | void;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  const groups = timeline(turn.blocks ?? [turn.reply]);
  const [copied, setCopied] = useState("");
  async function copy() {
    try {
      await navigator.clipboard.writeText(turn.reply);
      setCopied("已复制");
    } catch {
      setCopied("复制失败");
    }
    setTimeout(() => setCopied(""), 1600);
  }
  return (
    <>
      <div className="reply">
        {groups.map((g, i) => {
          if (typeof g === "string")
            return (
              <Message
                key={i}
                text={g}
                live={!!status && i === groups.length - 1}
                projectPath={projectPath}
                onOpenFile={onOpenFile}
              />
            );
          if (g.length === 1)
            return g[0].kind === "approval" && g[0].approval ? (
              <ApprovalCard
                key={g[0].id ?? i}
                approval={g[0].approval}
                onApprove={onApprove}
              />
            ) : (
              <Operation key={i} item={g[0]} />
            );
          const count = g.filter(running).length;
          const failed = g.filter(
            (b) => b.status === "failed" || b.status === "declined",
          ).length;
          return (
            <details key={i} className="group">
              <summary>
                <Icon name="term" />
                {g.length} 项
                {(
                  {
                    commandExecution: "命令",
                    read: "读取",
                    search: "搜索",
                    edit: "编辑",
                  } as Record<string, string>
                )[g[0].kind!] ??
                  g[0].label ??
                  "操作"}
                {count > 0 && <span>{count} 项进行中</span>}
                {failed > 0 && (
                  <span className="error">{failed} 项失败或拒绝</span>
                )}
                <Icon name="right" />
              </summary>
              {g.map((item, j) => (
                <Operation key={j} item={item} />
              ))}
            </details>
          );
        })}
      </div>
      {turn.started != null && (
        <small className={"progress " + (status ? "live" : "")}>
          {status || turn.outcome} ·{" "}
          <Clock start={turn.started} end={turn.ended} />
        </small>
      )}
      {turn.notice && <div className="error">{turn.notice}</div>}
      {turn.reply && (
        <button className="copy" title="复制回复" onClick={copy}>
          <Icon name="copy" />
          {copied}
        </button>
      )}
    </>
  );
});
