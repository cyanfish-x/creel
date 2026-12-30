import {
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
import Markdown, { type Components } from "react-markdown";
import gfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import { useStrings } from "./i18n";
import { isMermaidLanguage } from "./mermaid";
import { MermaidBlock } from "./MermaidBlock";
import { isInlineMathClass, isMathLanguage, preprocessMath } from "./math";
import { MathBlock, MathInline } from "./MathView";
import mentionStyles from "./mention.module.css";
import { dockCx } from "./dockStyles";
import {
  isImageFile,
  isSvgFile,
  readImage,
  resolveRelativePath,
} from "./fs";

const PreviewInPreContext = createContext(false);

const PREVIEW_REMARK_PLUGINS: ComponentProps<typeof Markdown>["remarkPlugins"] = [
  gfm,
  [remarkMath, { singleDollarTextMath: false }],
];

const SANITIZE_SCHEMA = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    "*": [...(defaultSchema.attributes?.["*"] ?? []), "align"],
    code: [["className", /^language-./, "math-inline", "math-display"]],
    img: [
      ...(defaultSchema.attributes?.img ?? []),
      "src",
      "alt",
      "title",
      "width",
      "height",
    ],
  },
};

type LocalImageProps = {
  projectId: number;
  basePath: string;
  external?: boolean;
  src?: string;
  alt?: string;
  title?: string;
  width?: string | number;
  height?: string | number;
};

function LocalImage({
  projectId,
  basePath,
  external = false,
  src,
  alt,
  title,
  width,
  height,
}: LocalImageProps) {
  const [dataUrl, setDataUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  const resolved = useMemo(() => {
    if (!src || external) return null;
    return resolveRelativePath(basePath, src);
  }, [basePath, external, src]);

  const isLocalSupported =
    resolved != null && (isImageFile(resolved) || isSvgFile(resolved));

  useEffect(() => {
    if (!isLocalSupported || !resolved) {
      setDataUrl(null);
      setFailed(false);
      return;
    }
    let cancelled = false;
    setDataUrl(null);
    setFailed(false);
    void readImage(projectId, resolved)
      .then((res) => {
        if (cancelled) return;
        if (res.dataUrl) {
          setDataUrl(res.dataUrl);
        } else {
          setFailed(true);
        }
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, resolved, isLocalSupported]);

  if (!src) return null;
  if (src.startsWith("data:")) {
    return (
      <img
        src={src}
        alt={alt ?? ""}
        title={title}
        width={width}
        height={height}
      />
    );
  }
  if (isLocalSupported && dataUrl) {
    return (
      <img
        src={dataUrl}
        alt={alt ?? ""}
        title={title}
        width={width}
        height={height}
      />
    );
  }
  if (isLocalSupported && !failed) {
    return (
      <span className={dockCx("fvMdImgPlaceholder")}>{alt || resolved}</span>
    );
  }
  return (
    <span className={dockCx("fvMdImgFallback")} title={src}>
      {alt || src}
    </span>
  );
}

function headingSlug(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/\s+/g, "-")
    .replace(/[^\p{L}\p{N}_-]/gu, "");
}

type Props = {
  content: string;
  projectId: number;
  filePath: string;
  external?: boolean;
  onOpenFile: (relPath: string, line?: number) => void;
};

export type FrontmatterEntry = {
  key: string;
  value: string;
};

/**
 * 解析 Markdown 开头的 YAML frontmatter（`--- ... ---`）。
 * 仅在首行存在分隔符、后续存在闭合行且至少包含一个 `key: value` 键值对时剥离，
 * 避免误吞普通水平分割线或 Setext 标题。
 */
export function splitFrontmatter(content: string): {
  entries: FrontmatterEntry[];
  body: string;
} {
  const normalized = content.startsWith("\uFEFF") ? content.slice(1) : content;
  const openMatch = /^---[ \t]*\r?\n/.exec(normalized);
  if (!openMatch) {
    return { entries: [], body: content };
  }

  const rest = normalized.slice(openMatch[0].length);
  const lines = rest.split(/\r?\n/);
  let closeIdx = -1;
  for (let i = 0; i < lines.length; i++) {
    const t = lines[i].trim();
    if (t === "---" || t === "...") {
      closeIdx = i;
      break;
    }
  }
  if (closeIdx === -1) {
    return { entries: [], body: content };
  }

  const rawLines = lines.slice(0, closeIdx);
  const entries: FrontmatterEntry[] = [];
  for (let i = 0; i < rawLines.length; i++) {
    const line = rawLines[i];
    if (!line.trim() || line.trim().startsWith("#")) continue;
    const match = /^([A-Za-z0-9_.-]+)[ \t]*:(?:[ \t]+(.*))?$/.exec(line);
    if (!match) {
      if (entries.length > 0 && /^[ \t]+/.test(line)) {
        const prev = entries[entries.length - 1];
        const cont = line.trim();
        prev.value = prev.value ? `${prev.value} ${cont}` : cont;
        continue;
      }
      continue;
    }
    const key = match[1];
    let rawVal = (match[2] ?? "").trim();
    // 处理 YAML 块标量（| / > / |- / >-）或引号包裹
    if (rawVal === "|" || rawVal === ">" || rawVal === "|-" || rawVal === ">-") {
      rawVal = "";
    } else if (
      rawVal.length >= 2 &&
      ((rawVal.startsWith('"') && rawVal.endsWith('"')) ||
        (rawVal.startsWith("'") && rawVal.endsWith("'")))
    ) {
      rawVal = rawVal.slice(1, -1);
    }
    entries.push({ key, value: rawVal });
  }

  if (entries.length === 0) {
    return { entries: [], body: content };
  }

  const body = lines.slice(closeIdx + 1).join("\n").replace(/^\r?\n+/, "");
  return { entries, body };
}

type PreviewHastNode = {
  type?: string;
  value?: string;
  properties?: { className?: unknown };
  children?: PreviewHastNode[];
};

function PreviewCode({
  className,
  children,
}: {
  className?: string;
  children?: ReactNode;
}) {
  const inPre = useContext(PreviewInPreContext);
  if (!inPre && isInlineMathClass(className)) {
    const raw =
      typeof children === "string"
        ? children
        : Array.isArray(children)
          ? children.join("")
          : String(children ?? "");
    return <MathInline code={raw} />;
  }
  return <code className={className}>{children}</code>;
}

function PreviewPre({
  children,
  node,
}: {
  children?: ReactNode;
  node?: PreviewHastNode;
}) {
  const code = node?.children?.[0];
  const classes =
    code?.type === "element" ? code.properties?.className : undefined;
  const language = Array.isArray(classes)
    ? classes
        .map(String)
        .find((name) => name.startsWith("language-"))
        ?.slice(9)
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
    return <MathBlock code={rawText} />;
  }
  return (
    <PreviewInPreContext.Provider value={true}>
      <pre>{children}</pre>
    </PreviewInPreContext.Provider>
  );
}

export const MarkdownPreview = memo(function MarkdownPreview({
  content,
  projectId,
  filePath,
  external = false,
  onOpenFile,
}: Props) {
  const s = useStrings();
  const scrollRef = useRef<HTMLDivElement>(null);
  const onOpenFileRef = useRef(onOpenFile);
  onOpenFileRef.current = onOpenFile;
  const { entries: frontmatter, body } = useMemo(
    () => splitFrontmatter(content),
    [content],
  );
  const processedBody = useMemo(() => preprocessMath(body), [body]);

  const components = useMemo<Components>(
    () => ({
      img: ({ src, alt, title, width, height }) => (
        <LocalImage
          projectId={projectId}
          basePath={filePath}
          external={external}
          src={typeof src === "string" ? src : undefined}
          alt={alt}
          title={title}
          width={width}
          height={height}
        />
      ),
      a: ({ href, title, children }) => {
        if (href?.startsWith("#")) {
          const target = headingSlug(decodeURIComponent(href.slice(1)));
          return (
            <button
              type="button"
              className={mentionStyles.fileRefLink}
              title={title || href}
              onClick={() => {
                const root = scrollRef.current;
                if (!root || !target) return;
                const headings = root.querySelectorAll("h1,h2,h3,h4,h5,h6");
                for (const h of headings) {
                  if (headingSlug(h.textContent ?? "") === target) {
                    h.scrollIntoView({ behavior: "smooth", block: "start" });
                    break;
                  }
                }
              }}
            >
              {children}
            </button>
          );
        }
        if (href && !external) {
          const resolved = resolveRelativePath(filePath, href);
          if (resolved) {
            return (
              <button
                type="button"
                className={mentionStyles.fileRefLink}
                title={title || s.markdown.clickToPreview(resolved)}
                onClick={() => onOpenFileRef.current(resolved)}
              >
                {children}
              </button>
            );
          }
        }
        return <span title={title || href}>{children}</span>;
      },
      pre: PreviewPre,
      code: ({ className, children }) => (
        <PreviewCode className={className}>{children}</PreviewCode>
      ),
      table: ({ children }) => (
        <div className="table">
          <table>{children}</table>
        </div>
      ),
    }),
    [projectId, filePath, external, s],
  );

  return (
    <div className={dockCx("fvMdScroll")} ref={scrollRef}>
      <article className={dockCx("fvMdBody reply")}>
        {frontmatter.length > 0 && (
          <dl className={dockCx("fvMdFrontmatter")}>
            {frontmatter.map((item, idx) => (
              <div className={dockCx("fvMdFrontmatterRow")} key={`${item.key}-${idx}`}>
                <dt>{item.key}</dt>
                <dd>{item.value || "—"}</dd>
              </div>
            ))}
          </dl>
        )}
        <Markdown
          remarkPlugins={PREVIEW_REMARK_PLUGINS}
          rehypePlugins={[rehypeRaw, [rehypeSanitize, SANITIZE_SCHEMA]]}
          components={components}
        >
          {processedBody}
        </Markdown>
      </article>
    </div>
  );
});
