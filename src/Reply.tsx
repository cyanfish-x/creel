import {
  Children,
  createContext,
  memo,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentProps,
  type ReactNode,
} from "react";
import { isTauri } from "@tauri-apps/api/core";
import Markdown, { defaultUrlTransform, type Components } from "react-markdown";
import gfm from "remark-gfm";
import remarkMath from "remark-math";
import remend from "remend";
import type { ChatImage } from "./attachments";
import { displayMessages } from "./codexMessages";
import {
  running,
  type Activity,
  type ActivityFile,
  type Approval,
  type Turn,
} from "./chat";
import { baseName, formatBytes, readImage } from "./fs";
import {
  normalizeAbsoluteFilePath,
  normalizeProjectRelPath,
  parseAbsoluteFileRef,
  parseFileRef,
  resolveInlineFileRef,
  splitMentions,
} from "./fileRef";
import { formatError } from "./errors";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { isMermaidLanguage } from "./mermaid";
import { MermaidBlock } from "./MermaidBlock";
import { isInlineMathClass, isMathLanguage, preprocessMath } from "./math";
import { MathBlock, MathInline } from "./MathView";
import { MessageActions } from "./MessageActions";
import { canInspectSubAgent } from "./subagent";
import mentionStyles from "./mention.module.css";
import type {
  ActivityKindKey,
  ActivityStatusKey,
  ApprovalOptionKind,
  ApprovalOutcomeKey,
  ApprovalTitleKey,
  ChatPhaseKey,
  TurnOutcomeKey,
} from "./locales/en";

type OpenFileFn = (path: string, line?: number) => void;
type OpenUrlFn = (url: string) => void;
type PreviewImageFn = (src: string, image: ChatImage) => void;
type ImageContextMenuFn = (
  image: ChatImage,
  e: React.MouseEvent,
  elevated?: boolean,
) => void;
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

const REPLY_REMARK_PLUGINS: ComponentProps<typeof Markdown>["remarkPlugins"] = [
  gfm,
  [remarkMath, { singleDollarTextMath: false }],
];

function replyUrlTransform(value: string): string {
  // 允许 Markdown 中的本地 file:// 引用进入 components.a 校验，避免被默认协议白名单清空。
  if (/^file:\/\//i.test(value.trimStart())) return value;
  return defaultUrlTransform(value);
}

function CodeBlock({ text, language, children }: {
  text: string;
  language?: string;
  children: ReactNode;
}) {
  const s = useStrings();
  return (
    <div className="messageCode">
      <div className="messageCodeHeader">
        <span>{language}</span>
        <MessageActions text={text} label={s.markdown.copyCode} />
      </div>
      <InPreContext.Provider value={true}>
        <pre>{children}</pre>
      </InPreContext.Provider>
    </div>
  );
}

function renderMentions(
  children: ReactNode,
  projectPath?: string,
  onOpenFile?: OpenFileFn,
  clickToPreview?: (path: string) => string,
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
      const fullPath = `${part.ref.path}${part.ref.line ? `:${part.ref.line}` : ""}`;
      return (
        <button
          key={i}
          type="button"
          className={`${mentionStyles.mentionPill} mentionPill`}
          title={clickToPreview ? clickToPreview(fullPath) : fullPath}
          onClick={() => onOpenFile(part.ref.path, part.ref.line)}
        >
          <Icon name="file" />
          <span className={mentionStyles.mentionPillText}>{label}</span>
        </button>
      );
    });
  });
}

function InlineCode({
  children,
  className,
  live,
  projectPath,
  onOpenFile,
}: {
  children?: ReactNode;
  className?: string;
  live?: boolean;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
}) {
  const inPre = useContext(InPreContext);
  const s = useStrings();
  if (!inPre && isInlineMathClass(className)) {
    const raw =
      typeof children === "string"
        ? children
        : Array.isArray(children)
          ? children.join("")
          : String(children ?? "");
    return <MathInline code={raw} live={live} />;
  }
  if (
    !inPre &&
    !className &&
    onOpenFile &&
    typeof children === "string" &&
    !children.includes("\n")
  ) {
    const ref = resolveInlineFileRef(children, projectPath, { strict: true });
    if (ref) {
      const fullPath = `${ref.path}${ref.line ? `:${ref.line}` : ""}`;
      return (
        <button
          type="button"
          className={mentionStyles.inlineFileCode}
          title={s.markdown.clickToPreview(fullPath)}
          onClick={() => onOpenFile(ref.path, ref.line)}
        >
          {children}
        </button>
      );
    }
  }
  return <code className={className}>{children}</code>;
}

type HastNode = {
  type?: string;
  value?: string;
  properties?: { className?: unknown };
  children?: HastNode[];
};

function ReplyPre({
  children,
  node,
  live,
}: {
  children?: ReactNode;
  node?: HastNode;
  live?: boolean;
}) {
  const code = node?.children?.[0];
  const classes = code?.type === "element" ? code.properties?.className : undefined;
  const language = Array.isArray(classes)
    ? classes.map(String).find((name) => name.startsWith("language-"))?.slice(9)
    : undefined;
  const rawText =
    code?.type === "element" && code.children
      ? code.children
          .map((child) => (child.type === "text" ? (child.value ?? "") : ""))
          .join("")
      : "";
  if (isMermaidLanguage(language) && rawText.trim()) {
    return <MermaidBlock code={rawText} />;
  }
  if (isMathLanguage(language) && rawText.trim()) {
    return <MathBlock code={rawText} live={live} />;
  }
  return (
    <CodeBlock language={language} text={rawText}>
      {children}
    </CodeBlock>
  );
}

export const TextBlock = memo(function TextBlock({
  text,
  live = false,
  projectPath,
  onOpenFile,
  onOpenUrl,
}: {
  text: string;
  live?: boolean;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
}) {
  const s = useStrings();
  const processedText = useMemo(() => preprocessMath(text), [text]);
  const components = useMemo<Components>(
    () => ({
      img: ({ alt }) => <span>{alt}</span>,
      a: ({ href, children }) => {
        if (href) {
          if (onOpenFile) {
            const ref = resolveInlineFileRef(href, projectPath, {
              strict: false,
              decode: true,
            });
            if (ref) {
              const fullPath = `${ref.path}${ref.line ? `:${ref.line}` : ""}`;
              return (
                <button
                  type="button"
                  className={mentionStyles.fileRefLink}
                  title={s.markdown.clickToPreview(fullPath)}
                  onClick={() => onOpenFile(ref.path, ref.line)}
                >
                  {children}
                </button>
              );
            }
            const absRef = parseAbsoluteFileRef(href, { decode: true });
            if (absRef) {
              const fullPath = `${absRef.path}${absRef.line ? `:${absRef.line}` : ""}`;
              return (
                <button
                  type="button"
                  className={mentionStyles.fileRefLink}
                  title={s.markdown.clickToPreview(fullPath)}
                  onClick={() => onOpenFile(absRef.path, absRef.line)}
                >
                  {children}
                </button>
              );
            }
          } else {
            const absRef = parseAbsoluteFileRef(href, { decode: true });
            if (absRef) {
              return <span title={absRef.path}>{children}</span>;
            }
          }
          if (/^https?:\/\//i.test(href)) {
            if (onOpenUrl) {
              return (
                <button
                  type="button"
                  className={mentionStyles.fileRefLink}
                  title={href}
                  onClick={() => onOpenUrl(href)}
                >
                  {children}
                </button>
              );
            }
            return (
              <a
                className={mentionStyles.fileRefLink}
                href={href}
                target="_blank"
                rel="noreferrer"
              >
                {children}
              </a>
            );
          }
          if (/^mailto:/i.test(href)) {
            return (
              <a className={mentionStyles.fileRefLink} href={href}>
                {children}
              </a>
            );
          }
        }
        return <span>{children}</span>;
      },
      pre: ({ children, node }) => (
        <ReplyPre node={node as HastNode | undefined} live={live}>
          {children}
        </ReplyPre>
      ),
      code: ({ className, children }) => (
        <InlineCode
          className={className}
          live={live}
          projectPath={projectPath}
          onOpenFile={onOpenFile}
        >
          {children}
        </InlineCode>
      ),
      p: ({ children }) => (
        <p>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </p>
      ),
      li: ({ children }) => (
        <li>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </li>
      ),
      td: ({ children, style }) => (
        <td style={style}>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </td>
      ),
      th: ({ children, style }) => (
        <th style={style}>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </th>
      ),
      strong: ({ children }) => (
        <strong>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </strong>
      ),
      em: ({ children }) => (
        <em>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </em>
      ),
      blockquote: ({ children }) => (
        <blockquote>
          {renderMentions(
            children,
            projectPath,
            onOpenFile,
            s.markdown.clickToPreview,
          )}
        </blockquote>
      ),
      table: ({ children }) => (
        <div className="table">
          <table>{children}</table>
        </div>
      ),
    }),
    [live, projectPath, onOpenFile, onOpenUrl, s],
  );
  return (
    <Markdown
      remarkPlugins={REPLY_REMARK_PLUGINS}
      skipHtml
      urlTransform={replyUrlTransform}
      components={components}
    >
      {processedText}
    </Markdown>
  );
});

function hasOddPrecedingBackslashes(text: string, index: number): boolean {
  let count = 0;
  for (let i = index - 1; i >= 0 && text[i] === "\\"; i--) count++;
  return count % 2 === 1;
}

// 流式阶段缓存已闭合段落。结束后整篇解析，恢复跨段引用。
export function pieces(text: string) {
  const parts: string[] = [];
  let start = 0,
    fence = "",
    mathFence: "" | "$$" | "\\[" = "";
  for (const m of text.matchAll(
    /^ {0,3}(`{3,}|~{3,})[^\n]*|^ {0,3}(\$\$)[^\n]*|\\\[|\\\]|\n\n+/gm,
  )) {
    if (m[1]) {
      if (!fence && !mathFence) {
        if (m.index > start && text.slice(m.index - 2, m.index) === "\n\n") {
          parts.push(text.slice(start, m.index));
          start = m.index;
        }
        fence = m[1];
      } else if (
        fence &&
        m[1].startsWith(fence) &&
        !m[0].trim().slice(m[1].length).trim()
      )
        fence = "";
    } else if (m[2]) {
      if (!fence && mathFence !== "\\[") {
        const afterOpen = m[0].slice(m[0].indexOf("$$") + 2);
        const closesOnSameLine = /(?<!\\)\$\$/.test(afterOpen);
        if (!closesOnSameLine) {
          mathFence = mathFence === "$$" ? "" : "$$";
        }
      }
    } else if (m[0] === "\\[") {
      if (!fence && !mathFence && !hasOddPrecedingBackslashes(text, m.index)) {
        mathFence = "\\[";
      }
    } else if (m[0] === "\\]") {
      if (
        !fence &&
        mathFence === "\\[" &&
        !hasOddPrecedingBackslashes(text, m.index)
      ) {
        mathFence = "";
      }
    } else if (!fence && !mathFence && m.index - start >= 500) {
      const end = m.index + m[0].length;
      if (/^\S/.test(text.slice(end, end + 1))) {
        parts.push(text.slice(start, end));
        start = end;
      }
    }
  }
  let tail = text.slice(start);
  if (!fence && !mathFence) {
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
      { linkMode: "text-only", katex: false },
    );
  }
  parts.push(tail);
  return parts;
}
function elapsed(ms: number, s: ReturnType<typeof useStrings>) {
  if (ms < 1000) return s.reply.underOneSec;
  const totalSeconds = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const mins = Math.floor((totalSeconds % 3600) / 60);
  const secs = totalSeconds % 60;
  const parts: string[] = [];
  if (hours > 0) parts.push(s.reply.durationHour(hours));
  if (mins > 0) parts.push(s.reply.durationMin(mins));
  if (secs > 0 || parts.length === 0) parts.push(s.reply.durationSec(secs));
  return parts.join(" ");
}
function Clock({ start, end }: { start: number; end?: number }) {
  const s = useStrings();
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (end != null) return;
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [end]);
  return <span>{elapsed((end ?? now) - start, s)}</span>;
}
const FILE_OP_KINDS = new Set(["read", "edit", "fileChange", "delete", "move"]);

function groupKind(kind?: string): string | undefined {
  return kind === "fileChange" ? "edit" : kind;
}

function fileOpVerb(
  kind: string | undefined,
  active: boolean,
  s: ReturnType<typeof useStrings>,
): string {
  switch (kind) {
    case "read":
      return active ? s.reply.fileVerbs.readActive : s.reply.fileVerbs.readDone;
    case "edit":
    case "fileChange":
      return active ? s.reply.fileVerbs.editActive : s.reply.fileVerbs.editDone;
    case "delete":
      return active
        ? s.reply.fileVerbs.deleteActive
        : s.reply.fileVerbs.deleteDone;
    case "move":
      return active ? s.reply.fileVerbs.moveActive : s.reply.fileVerbs.moveDone;
    default:
      return active
        ? s.reply.fileVerbs.otherActive
        : s.reply.fileVerbs.otherDone;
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
  if (kind === "reasoning") return "think";
  if (kind === "browserComplete") return "browser";
  if (kind === "imageGeneration") return "image";
  if (kind && FILE_OP_KINDS.has(kind)) return "file";
  if (kind === "search" || kind === "webSearch") return "search";
  if (kind === "subAgent" || kind === "collabAgentToolCall") return "subagent";
  if (kind === "sleep") return "clock";
  return "term";
}

function isOuterActivity(b: string | Activity): b is Activity {
  return (
    typeof b !== "string" &&
    (b.kind === "approval" ||
      (b.kind === "imageGeneration" && !running(b) && Boolean(b.imagePath)))
  );
}

const GeneratedImageCard = memo(function GeneratedImageCard({
  item,
  projectId,
  onOpenFile,
  onPreviewImage,
  onImageContextMenu,
}: {
  item: Activity;
  projectId?: number;
  onOpenFile?: OpenFileFn;
  onPreviewImage?: PreviewImageFn;
  onImageContextMenu?: ImageContextMenuFn;
}) {
  const s = useStrings();
  const imagePath = item.imagePath ?? "";
  const fileName = baseName(imagePath) || s.activityKinds.imageGeneration;
  const [dataUrl, setDataUrl] = useState<string | null>(null);
  const [meta, setMeta] = useState<{ mime: string; size: number } | null>(null);
  const [tooLarge, setTooLarge] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const [reloadNonce, setReloadNonce] = useState(0);

  useEffect(() => {
    if (!imagePath || projectId == null || !isTauri()) {
      setDataUrl(null);
      setMeta(null);
      setTooLarge(null);
      setError("");
      setLoading(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    setError("");
    setTooLarge(null);
    void readImage(projectId, imagePath, true)
      .then((res) => {
        if (cancelled) return;
        setMeta({ mime: res.mime, size: res.size });
        if (res.truncated || !res.dataUrl) {
          setDataUrl(null);
          setTooLarge(res.size);
        } else {
          setDataUrl(res.dataUrl);
        }
      })
      .catch((err) => {
        if (cancelled) return;
        setDataUrl(null);
        setError(formatError(err, s.errors));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [imagePath, projectId, reloadNonce, s.errors]);

  const chatImage: ChatImage = useMemo(
    () => ({
      id: "",
      path: imagePath,
      mime: meta?.mime ?? "image/png",
      size: meta?.size ?? 0,
      name: fileName,
    }),
    [fileName, imagePath, meta],
  );

  const openInTab = () => {
    if (onOpenFile && imagePath) onOpenFile(imagePath);
  };

  return (
    <figure
      className="genImgCard"
      data-activity-id={item.id ?? undefined}
      onContextMenu={
        onImageContextMenu
          ? (e) => onImageContextMenu(chatImage, e, false)
          : undefined
      }
    >
      {dataUrl ? (
        <button
          type="button"
          className="genImgBtn"
          title={s.main.clickZoom}
          onClick={() => {
            if (onPreviewImage) onPreviewImage(dataUrl, chatImage);
            else openInTab();
          }}
        >
          <img src={dataUrl} alt={fileName} />
        </button>
      ) : (
        <div className={error ? "genImgFallback error" : "genImgFallback"}>
          <Icon name={error ? "alert" : "image"} />
          <span className="clip" title={error || imagePath}>
            {tooLarge != null
              ? s.fileTab.imageTooLarge(formatBytes(tooLarge))
              : loading
                ? s.reply.generatedImageLoading
                : error
                  ? `${s.reply.generatedImageLoadFailed}: ${error}`
                  : fileName}
          </span>
          {error && projectId != null && (
            <button
              type="button"
              className="genImgAction"
              onClick={() => setReloadNonce((n) => n + 1)}
            >
              {s.fileTab.retry}
            </button>
          )}
        </div>
      )}
      <figcaption className="genImgCaption">
        <span className="genImgName clip" title={imagePath}>
          <Icon name="image" />
          {fileName}
        </span>
        {item.duration != null && (
          <span className="genImgMeta">{elapsed(item.duration, s)}</span>
        )}
        {onOpenFile && imagePath && (
          <button
            type="button"
            className="genImgAction"
            onClick={openInTab}
          >
            {s.reply.generatedImageOpenTab}
          </button>
        )}
      </figcaption>
    </figure>
  );
});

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
  const s = useStrings();
  const isRunning = running(item);
  const isFailed = item.status === "failed" || item.status === "declined";
  const verb = fileOpVerb(item.kind, isRunning, s);
  const statusLabel =
    item.status && item.status !== "completed"
      ? (s.activityStatuses[item.status as ActivityStatusKey] ?? item.status)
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
            <span
              className={isRunning ? "fileOpVerb statusShimmer" : "fileOpVerb"}
            >
              {verb}
            </span>
            {canOpenFile && targetPath ? (
              <button
                type="button"
                className="fileOpFile"
                title={s.reply.clickOpenLatest(
                  `${displayPath}${file.line ? `:${file.line}` : ""}`,
                )}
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
                title={s.reply.viewDiff}
                aria-label={s.reply.viewDiffAria(
                  displayName,
                  file.additions ?? 0,
                  file.deletions ?? 0,
                )}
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
              <span className="fileOpDiff static" aria-label={s.reply.lineCountsAria}>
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
            <span>{s.reply.viewErrorDetails}</span>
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
  agent,
  fallbackKey,
  projectPath,
  onOpenFile,
  onOpenDiff,
  onOpenSubAgent,
}: {
  item: Activity;
  agent?: string;
  fallbackKey: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenDiff?: OpenDiffFn;
  onOpenSubAgent?: (item: Activity) => void;
}) {
  const s = useStrings();
  const files = resolveActivityFiles(item, projectPath);
  if (item.kind === "browserComplete") {
    return (
      <div className="browserComplete">
        <Icon name="browser" />
        <span>{s.reply.browserEnded}</span>
        {item.label && (
          <span className="clip" title={item.label}>
            {item.label}
          </span>
        )}
      </div>
    );
  }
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
  const knownKind = item.kind as ActivityKindKey | undefined;
  const subState = item.subAgent?.state || item.status;
  let label = item.label || s.activityKinds.toolCall;
  if (
    knownKind &&
    (knownKind === "commandExecution" ||
      knownKind === "fileChange" ||
      knownKind === "webSearch" ||
      knownKind === "approval_denied" ||
      knownKind === "sleep" ||
      knownKind === "imageGeneration")
  ) {
    label = s.activityKinds[knownKind];
  } else if (knownKind === "reasoning") {
    label = running(item) ? s.reply.reasoningActive : s.reply.reasoningDone;
  } else if (knownKind === "collabAgentToolCall") {
    const toolKey = item.toolName || item.label || "";
    label =
      (s.subAgentTools as Record<string, string>)[toolKey] ??
      s.activityKinds.collabAgentToolCall;
  } else if (knownKind === "subAgent") {
    const rawName = item.subAgent?.role || item.label || item.subAgent?.path || "";
    label = rawName
      ? `${s.activityKinds.subAgent} · ${rawName}`
      : s.activityKinds.subAgent;
  } else if (knownKind === "execute" && item.label) {
    label = item.label;
  }
  const statusText =
    knownKind === "reasoning"
      ? ""
      : subState
        ? (s.activityStatuses[subState as ActivityStatusKey] ?? subState)
        : item.status
          ? (s.activityStatuses[item.status as ActivityStatusKey] ?? item.status)
          : "";
  const subMetaParts = [
    item.subAgent?.typeName && item.subAgent.role ? item.subAgent.typeName : "",
    item.subAgent?.model ?? "",
    item.subAgent?.effort ?? "",
    item.subAgent?.path && item.subAgent.path !== item.label
      ? item.subAgent.path
      : "",
    item.subAgent?.lastActivity ?? "",
  ].filter(Boolean);
  const bodyParts = [
    subMetaParts.length ? subMetaParts.join(" · ") : "",
    item.command ?? "",
    item.subAgent?.lastMessage
      ? `${s.reply.subAgentResult}: ${item.subAgent.lastMessage}`
      : "",
    item.truncated
      ? [s.chat.truncatedTail, item.detail].filter(Boolean).join("\n")
      : (item.detail ?? ""),
  ].filter(Boolean);
  const isError =
    item.status === "failed" ||
    item.status === "declined" ||
    subState === "errored";
  const isRunning = running(item) && !isError;
  const inspectableSubAgent =
    knownKind === "subAgent" &&
    Boolean(onOpenSubAgent) &&
    canInspectSubAgent(agent, item.subAgent?.threadId);
  return (
    <details
      className={knownKind === "reasoning" ? "reasoningOp" : undefined}
      data-activity-id={item.id ?? fallbackKey}
    >
      <summary className={isError ? "error" : ""}>
        <Icon name={activityIcon(item.kind)} />
        <span className={isRunning ? "clip statusShimmer" : "clip"} title={label}>
          {label}
        </span>
        <span>{statusText}</span>
        {item.duration != null ? (
          <span>{elapsed(item.duration, s)}</span>
        ) : running(item) && item.start != null ? (
          <Clock start={item.start} />
        ) : null}
        {item.exit != null && <span>{s.reply.exitCode(item.exit)}</span>}
        {inspectableSubAgent && (
          <button
            type="button"
            className="subAgentOpenBtn"
            title={s.reply.viewSubAgent}
            onClick={(e) => {
              e.preventDefault();
              e.stopPropagation();
              onOpenSubAgent?.(item);
            }}
          >
            {s.reply.viewSubAgent}
          </button>
        )}
        <Icon name="right" />
      </summary>
      {bodyParts.length > 0 && <pre>{bodyParts.join("\n")}</pre>}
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
  const s = useStrings();
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState("");
  const resolved = !!approval.outcome;
  const disabled = resolved || submitting || !onApprove;
  const titleKey = approval.titleKey as ApprovalTitleKey | undefined;
  const displayTitle =
    titleKey && Object.prototype.hasOwnProperty.call(s.approvalTitles, titleKey)
      ? s.approvalTitles[titleKey]
      : approval.title;
  const selectedKind = approval.selectedKind as ApprovalOptionKind | undefined;
  const outcomeKey = approval.outcome as ApprovalOutcomeKey | undefined;
  const badgeText =
    selectedKind &&
    Object.prototype.hasOwnProperty.call(s.approvalOptions, selectedKind)
      ? s.approvalOptions[selectedKind]
      : outcomeKey &&
          Object.prototype.hasOwnProperty.call(s.approvalOutcomes, outcomeKey)
        ? s.approvalOutcomes[outcomeKey]
        : (approval.selectedLabel ?? approval.outcome);
  const detailLines = [
    approval.detail,
    approval.grantRoot ? s.approval.grantRoot(approval.grantRoot) : "",
  ]
    .filter(Boolean)
    .join("\n");
  return (
    <div className={resolved ? "approval resolved" : "approval"}>
      <div className="approval-head">
        <strong>{displayTitle}</strong>
        {resolved && (
          <span className={`approval-badge ${approval.outcome}`}>
            {badgeText}
          </span>
        )}
      </div>
      {detailLines && (
        <pre className="approval-detail">
          <code>{detailLines}</code>
        </pre>
      )}
      {error && <div className="error approval-error">{error}</div>}
      {!resolved && (
        <div className="approval-actions">
          {approval.options.map((opt) => {
            const optKind = opt.kind as ApprovalOptionKind | undefined;
            const optLabel =
              optKind &&
              Object.prototype.hasOwnProperty.call(s.approvalOptions, optKind)
                ? s.approvalOptions[optKind]
                : opt.label;
            return (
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
                      setError(
                        s.approval.submitFailed(formatError(err, s.errors)),
                      );
                    },
                  );
                }}
              >
                {optLabel}
              </button>
            );
          })}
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
    if (
      b.kind === "approval" ||
      b.kind === "reasoning" ||
      b.kind === "browserComplete"
    ) {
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
  onOpenUrl,
}: {
  text: string;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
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
        <CodeBlock text={body} language={open[0].slice(open[1].length).trim().split(/\s+/)[0]}>
          <code>{body}</code>
        </CodeBlock>
      );
  }
  return (
    <TextBlock
      text={text}
      live
      projectPath={projectPath}
      onOpenFile={onOpenFile}
      onOpenUrl={onOpenUrl}
    />
  );
}
const Message = memo(function Message({
  text,
  live,
  projectPath,
  onOpenFile,
  onOpenUrl,
}: {
  text: string;
  live: boolean;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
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
            onOpenUrl={onOpenUrl}
          />
        ) : (
          <TextBlock
            key={i}
            text={part}
            projectPath={projectPath}
            onOpenFile={onOpenFile}
            onOpenUrl={onOpenUrl}
          />
        ),
      )}
    </>
  );
});
function isEmptyReasoning(b: string | Activity): boolean {
  return (
    typeof b !== "string" &&
    b.kind === "reasoning" &&
    !(b.detail && b.detail.trim())
  );
}

function renderGroups(
  groups: (string | Activity[])[],
  keyPrefix: string,
  live: boolean,
  s: ReturnType<typeof useStrings>,
  agent?: string,
  onApprove?: (approvalId: string, optionId: string) => Promise<void> | void,
  projectId?: number,
  projectPath?: string,
  onOpenFile?: OpenFileFn,
  onOpenUrl?: OpenUrlFn,
  onOpenDiff?: OpenDiffFn,
  onOpenSubAgent?: (item: Activity) => void,
  onPreviewImage?: PreviewImageFn,
  onImageContextMenu?: ImageContextMenuFn,
) {
  return groups.map((g, i) => {
    if (typeof g === "string")
      return (
        <Message
          key={`${keyPrefix}-${i}`}
          text={g}
          live={live && i === groups.length - 1}
          projectPath={projectPath}
          onOpenFile={onOpenFile}
          onOpenUrl={onOpenUrl}
        />
      );
    if (g.length === 1) {
      if (g[0].kind === "approval" && g[0].approval) {
        return (
          <ApprovalCard
            key={g[0].id ?? `${keyPrefix}-${i}`}
            approval={g[0].approval}
            onApprove={onApprove}
          />
        );
      }
      if (
        g[0].kind === "imageGeneration" &&
        !running(g[0]) &&
        g[0].imagePath
      ) {
        return (
          <GeneratedImageCard
            key={g[0].id ?? `${keyPrefix}-${i}`}
            item={g[0]}
            projectId={projectId}
            onOpenFile={onOpenFile}
            onPreviewImage={onPreviewImage}
            onImageContextMenu={onImageContextMenu}
          />
        );
      }
      return (
        <Operation
          key={`${keyPrefix}-${i}`}
          item={g[0]}
          agent={agent}
          fallbackKey={`${keyPrefix}-g${i}`}
          projectPath={projectPath}
          onOpenFile={onOpenFile}
          onOpenDiff={onOpenDiff}
          onOpenSubAgent={onOpenSubAgent}
        />
      );
    }
    const count = g.filter(running).length;
    const failed = g.filter(
      (b) => b.status === "failed" || b.status === "declined",
    ).length;
    const gk = groupKind(g[0].kind);
    return (
      <details key={`${keyPrefix}-${i}`} className="group">
        <summary>
          <Icon name={activityIcon(gk)} />
          {s.reply.groupCount(
            g.length,
            (
              {
                commandExecution: s.reply.groupNouns.commandExecution,
                read: s.reply.groupNouns.read,
                search: s.reply.groupNouns.search,
                edit: s.reply.groupNouns.edit,
              } as Record<string, string>
            )[gk!] ??
              g[0].label ??
              s.reply.groupNouns.other,
          )}
          {count > 0 && (
            <span className="statusShimmer">{s.reply.groupRunning(count)}</span>
          )}
          {failed > 0 && (
            <span className="error">{s.reply.groupFailed(failed)}</span>
          )}
          <Icon name="right" />
        </summary>
        {g.map((item, j) => (
          <Operation
            key={j}
            item={item}
            agent={agent}
            fallbackKey={`${keyPrefix}-g${i}-${j}`}
            projectPath={projectPath}
            onOpenFile={onOpenFile}
            onOpenDiff={onOpenDiff}
            onOpenSubAgent={onOpenSubAgent}
          />
        ))}
      </details>
    );
  });
}

export function partitionReplyBlocks(turn: Turn, agent?: string, live = false) {
  const { blocks, references } = displayMessages(turn, agent, live);
  const rawBlocks = blocks.filter(
    (b) => !isEmptyReasoning(b),
  );
  let lastVisibleProcessIdx = -1;
  for (let i = rawBlocks.length - 1; i >= 0; i--) {
    const b = rawBlocks[i];
    if (typeof b !== "string" && !isOuterActivity(b)) {
      lastVisibleProcessIdx = i;
      break;
    }
  }
  const hasProcessFold = lastVisibleProcessIdx >= 0;
  const processBlocks = hasProcessFold
    ? rawBlocks
        .slice(0, lastVisibleProcessIdx + 1)
        .filter((b) => typeof b === "string" || !isOuterActivity(b))
    : [];
  const outerBlocks = hasProcessFold
    ? rawBlocks
        .slice(0, lastVisibleProcessIdx + 1)
        .filter(isOuterActivity)
    : [];
  const outerApprovals = outerBlocks.filter((b) => b.kind === "approval");
  const tailBlocks = hasProcessFold
    ? rawBlocks.slice(lastVisibleProcessIdx + 1)
    : rawBlocks;
  const copyText = tailBlocks
    .filter((b): b is string => typeof b === "string" && b.trim().length > 0)
    .join("\n\n");
  return {
    references,
    hasProcessFold,
    processBlocks,
    outerBlocks,
    outerApprovals,
    tailBlocks,
    copyText,
  };
}

const MemoryReferences = memo(function MemoryReferences({
  references,
}: {
  references: NonNullable<Turn["memoryReferences"]>;
}) {
  const s = useStrings();
  return (
    <details className="turnProcess memoryReferences">
      <summary>
        <Icon name="history" />
        {s.reply.memoryCount(references.length)}
        <Icon name="right" />
      </summary>
      <div className="turnProcessBody">
        {references.map(({ location, note }, i) => (
          <div key={`${location}-${i}`}>
            <strong>{location}</strong>
            {note && <div>{note}</div>}
          </div>
        ))}
      </div>
    </details>
  );
});

export const Reply = memo(function Reply({
  onFork,
  agent,
  turn,
  status = "",
  onApprove,
  projectId,
  projectPath,
  onOpenFile,
  onOpenUrl,
  onOpenDiff,
  onOpenSubAgent,
  onPreviewImage,
  onImageContextMenu,
}: {
  onFork?: () => void;
  agent?: string;
  turn: Turn;
  status?: string;
  onApprove?: (approvalId: string, optionId: string) => Promise<void> | void;
  projectId?: number;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
  onOpenDiff?: OpenDiffFn;
  onOpenSubAgent?: (item: Activity) => void;
  onPreviewImage?: PreviewImageFn;
  onImageContextMenu?: ImageContextMenuFn;
}) {
  const s = useStrings();
  const isLive = !!status;
  const processRef = useRef<HTMLDetailsElement>(null);
  const prevLiveRef = useRef(isLive);
  useEffect(() => {
    if (prevLiveRef.current && !isLive && processRef.current) {
      processRef.current.open = false;
    }
    prevLiveRef.current = isLive;
  }, [isLive]);

  const {
    references,
    hasProcessFold,
    processBlocks,
    outerBlocks,
    tailBlocks,
    copyText,
  } = partitionReplyBlocks(turn, agent, isLive);
  const processGroups = hasProcessFold ? timeline(processBlocks) : [];
  const tailGroups = timeline(tailBlocks);

  const quiet = turn.automationDecision === "DONT_NOTIFY";
  const outcomeLabel = status
    ? (s.phases[status as ChatPhaseKey] ?? status)
    : turn.outcome && turn.outcome !== "completed"
      ? (s.outcomes[turn.outcome as TurnOutcomeKey] ?? turn.outcome)
      : "";
  const replyTs = turn.ended ?? turn.started;
  const isShimmering = isLive && status !== "waiting_approval";
  const statusContent = outcomeLabel ? (
    <>
      {isShimmering ? (
        <span className="statusShimmer">{outcomeLabel}</span>
      ) : (
        outcomeLabel
      )}
      {turn.started != null && (
        <>
          {" "}
          · <Clock start={turn.started} end={turn.ended} />
        </>
      )}
    </>
  ) : turn.started != null ? (
    s.reply.tookDuration(elapsed((turn.ended ?? Date.now()) - turn.started, s))
  ) : hasProcessFold ? (
    turn.noticeCode === "missing_reply" ? s.reply.processHistory : s.outcomes.completed
  ) : null;

  return (
    <>
      {turn.automation && !quiet && <small className="progress">{s.reply.automation}</small>}
      <div className="reply">
        {hasProcessFold && (
          <details
            ref={processRef}
            className="turnProcess"
            open={isLive ? true : undefined}
          >
            <summary className={isLive ? "live" : undefined}>
              <span className="turnProcessLabel">{statusContent}</span>
              <Icon name="right" />
            </summary>
            <div className="turnProcessBody">
              {renderGroups(
                processGroups,
                "p",
                isLive && tailGroups.length === 0,
                s,
                agent,
                onApprove,
                projectId,
                projectPath,
                onOpenFile,
                onOpenUrl,
                onOpenDiff,
                onOpenSubAgent,
                onPreviewImage,
                onImageContextMenu,
              )}
            </div>
          </details>
        )}
        {outerBlocks.map((item, i) =>
          item.kind === "approval" && item.approval ? (
            <ApprovalCard
              key={item.id ?? `oa-${i}`}
              approval={item.approval}
              onApprove={onApprove}
            />
          ) : item.kind === "imageGeneration" && item.imagePath ? (
            <GeneratedImageCard
              key={item.id ?? `oi-${i}`}
              item={item}
              projectId={projectId}
              onOpenFile={onOpenFile}
              onPreviewImage={onPreviewImage}
              onImageContextMenu={onImageContextMenu}
            />
          ) : null,
        )}
        {quiet ? (
          <details className="turnProcess">
            <summary>
              <span className="turnProcessLabel">{s.reply.quietAutomation}</span>
              <Icon name="right" />
            </summary>
            <div className="turnProcessBody">{copyText}</div>
          </details>
        ) : renderGroups(
          tailGroups,
          "t",
          isLive,
          s,
          agent,
          onApprove,
          projectId,
          projectPath,
          onOpenFile,
          onOpenUrl,
          onOpenDiff,
          onOpenSubAgent,
          onPreviewImage,
          onImageContextMenu,
        )}
        {references.length > 0 && <MemoryReferences references={references} />}
      </div>
      {!hasProcessFold && (turn.started != null || outcomeLabel) && (
        <small className={"progress " + (isLive ? "live" : "")}>
          {statusContent}
        </small>
      )}
      {(turn.noticeCode || turn.notice || turn.error) && (
        <div className="error">
          {[
            turn.noticeCode === "approval_denied"
              ? s.chat.approvalDeniedNotice
              : "",
            turn.noticeCode === "missing_reply" ? s.reply.missingReply : "",
            turn.notice,
            turn.error ? formatError(turn.error, s.errors) : "",
          ]
            .filter(Boolean)
            .join(" · ")}
        </div>
      )}
      {!quiet && !isLive && copyText && (
        <MessageActions
          text={copyText}
          ts={replyTs}
          fallbackTime={turn.time}
          label={s.reply.copyReply}
          onFork={onFork}
        />
      )}
    </>
  );
});
