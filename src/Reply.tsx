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
import {
  running,
  type Activity,
  type ActivityFile,
  type Approval,
  type Turn,
} from "./chat";
import { baseName } from "./fs";
import {
  normalizeAbsoluteFilePath,
  normalizeProjectRelPath,
  parseFileRef,
  resolveInlineFileRef,
  splitMentions,
} from "./fileRef";
import { Icon } from "./Icon";

type OpenFileFn = (path: string, line?: number) => void;
export type OpenDiffFn = (input: {
  key: string;
  path: string;
  diff: string;
  additions?: number;
  deletions?: number;
  line?: number;
  truncated?: boolean;
}) => void;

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
const FILE_OP_KINDS = new Set(["read", "edit", "fileChange", "delete", "move"]);

function groupKind(kind?: string): string | undefined {
  return kind === "fileChange" ? "edit" : kind;
}

function fileOpVerb(kind?: string, active?: boolean): string {
  switch (kind) {
    case "read":
      return active ? "正在读取" : "已读取";
    case "edit":
    case "fileChange":
      return active ? "正在编辑" : "已编辑";
    case "delete":
      return active ? "正在删除" : "已删除";
    case "move":
      return active ? "正在移动" : "已移动";
    default:
      return active ? "正在处理" : "已编辑";
  }
}

function fallbackFileFromLabel(
  label?: string,
  projectPath?: string,
): ActivityFile | null {
  if (!label) return null;
  const cleaned = label
    .trim()
    .replace(
      /^(?:file|read|reading|edit|edited|editing|write|wrote|writing|update|updated|create|created|delete|deleted|view|viewed|analyze|analyzed|modify|modified|patch|open|读取|编辑|修改|写入|新建|删除|查看)[\s:：]+/i,
      "",
    )
    .trim();
  if (!cleaned) return null;
  const ref = parseFileRef(cleaned, projectPath);
  if (ref) return { path: ref.path, ...(ref.line ? { line: ref.line } : {}) };
  if (/[\\/]/.test(cleaned)) return { path: cleaned };
  return null;
}

function resolveActivityFiles(
  item: Activity,
  projectPath?: string,
): ActivityFile[] {
  if (item.files?.length) return item.files;
  if (item.kind && FILE_OP_KINDS.has(item.kind)) {
    const fb = fallbackFileFromLabel(item.label, projectPath);
    if (fb) return [fb];
  }
  return [];
}

function activityIcon(kind?: string): string {
  if (kind && FILE_OP_KINDS.has(kind)) return "file";
  if (kind === "search" || kind === "webSearch") return "search";
  return "term";
}

const FileOperation = memo(function FileOperation({
  item,
  files,
  fallbackKey,
  projectPath,
  onOpenFile,
  onOpenDiff,
}: {
  item: Activity;
  files: ActivityFile[];
  fallbackKey: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenDiff?: OpenDiffFn;
}) {
  const isRunning = running(item);
  const isFailed = item.status === "failed" || item.status === "declined";
  const verb = fileOpVerb(item.kind, isRunning);
  const statusLabel =
    item.status && item.status !== "completed"
      ? (states[item.status] ?? item.status)
      : "";

  return (
    <div className="fileOp">
      {files.map((file, idx) => {
        const rel = normalizeProjectRelPath(file.path, projectPath);
        const abs = !rel ? normalizeAbsoluteFilePath(file.path) : null;
        const targetPath = rel ?? abs;
        const displayPath = rel ?? abs ?? file.path.replace(/\\/g, "/");
        const displayName = baseName(displayPath) || displayPath;
        const canOpenFile = Boolean(
          targetPath && onOpenFile && item.kind !== "delete",
        );
        const hasDiffText = Boolean(file.diff && file.diff.trim());
        const hasCounts = file.additions != null || file.deletions != null;
        const canOpenDiff = Boolean(hasDiffText && onOpenDiff);

        return (
          <div
            key={`${file.path}:${idx}`}
            className={`fileOpRow${isFailed ? " error" : ""}`}
          >
            <span className="fileOpVerb">{verb}</span>
            {canOpenFile && targetPath ? (
              <button
                type="button"
                className="fileOpFile"
                title={`${displayPath}${file.line ? `:${file.line}` : ""}（点击打开最新文件）`}
                onClick={() => onOpenFile?.(targetPath, file.line)}
              >
                <Icon name="file" />
                <span className="clip">{displayName}</span>
              </button>
            ) : (
              <span className="fileOpFile static" title={displayPath}>
                <Icon name="file" />
                <span className="clip">{displayName}</span>
              </span>
            )}
            {canOpenDiff ? (
              <button
                type="button"
                className="fileOpDiff"
                title="查看差异"
                aria-label={`查看 ${displayName} 差异（+${file.additions ?? 0} -${file.deletions ?? 0}）`}
                onClick={() =>
                  onOpenDiff?.({
                    key: `${item.id ?? fallbackKey}:${idx}:${file.path}`,
                    path: file.path,
                    diff: file.diff!,
                    additions: file.additions,
                    deletions: file.deletions,
                    line: file.line,
                    truncated: file.truncated,
                  })
                }
              >
                <span className="fileOpAdd">+{file.additions ?? 0}</span>
                <span className="fileOpDel">-{file.deletions ?? 0}</span>
              </button>
            ) : hasCounts ? (
              <span className="fileOpDiff static" aria-label="增删行数">
                <span className="fileOpAdd">+{file.additions ?? 0}</span>
                <span className="fileOpDel">-{file.deletions ?? 0}</span>
              </span>
            ) : null}
            {idx === 0 && statusLabel && (
              <span className="fileOpState">{statusLabel}</span>
            )}
            {idx === 0 && isRunning && item.start != null && (
              <Clock start={item.start} />
            )}
          </div>
        );
      })}
      {isFailed && item.detail && (
        <details className="fileOpErr">
          <summary className="error">
            <Icon name="alert" />
            <span>查看错误详情</span>
            <Icon name="right" />
          </summary>
          <pre>{item.detail}</pre>
        </details>
      )}
    </div>
  );
});

const Operation = memo(function Operation({
  item,
  fallbackKey,
  projectPath,
  onOpenFile,
  onOpenDiff,
}: {
  item: Activity;
  fallbackKey: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenDiff?: OpenDiffFn;
}) {
  const files = resolveActivityFiles(item, projectPath);
  if (files.length > 0) {
    return (
      <FileOperation
        item={item}
        files={files}
        fallbackKey={fallbackKey}
        projectPath={projectPath}
        onOpenFile={onOpenFile}
        onOpenDiff={onOpenDiff}
      />
    );
  }
  return (
    <details>
      <summary className={item.status === "failed" ? "error" : ""}>
        <Icon name={activityIcon(item.kind)} />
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
    const kind = groupKind(b.kind);
    const lastKind = Array.isArray(last) ? groupKind(last[0].kind) : undefined;
    if (
      Array.isArray(last) &&
      kind &&
      lastKind === kind &&
      (last[0].label === b.label ||
        ["commandExecution", "read", "search", "edit"].includes(kind))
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
  onOpenDiff,
}: {
  turn: Turn;
  status?: string;
  onApprove?: (approvalId: string, optionId: string) => Promise<void> | void;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenDiff?: OpenDiffFn;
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
              <Operation
                key={i}
                item={g[0]}
                fallbackKey={`g${i}`}
                projectPath={projectPath}
                onOpenFile={onOpenFile}
                onOpenDiff={onOpenDiff}
              />
            );
          const count = g.filter(running).length;
          const failed = g.filter(
            (b) => b.status === "failed" || b.status === "declined",
          ).length;
          const gk = groupKind(g[0].kind);
          return (
            <details key={i} className="group">
              <summary>
                <Icon name={activityIcon(gk)} />
                {g.length} 项
                {(
                  {
                    commandExecution: "命令",
                    read: "读取",
                    search: "搜索",
                    edit: "编辑",
                  } as Record<string, string>
                )[gk!] ??
                  g[0].label ??
                  "操作"}
                {count > 0 && <span>{count} 项进行中</span>}
                {failed > 0 && (
                  <span className="error">{failed} 项失败或拒绝</span>
                )}
                <Icon name="right" />
              </summary>
              {g.map((item, j) => (
                <Operation
                  key={j}
                  item={item}
                  fallbackKey={`g${i}-${j}`}
                  projectPath={projectPath}
                  onOpenFile={onOpenFile}
                  onOpenDiff={onOpenDiff}
                />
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
