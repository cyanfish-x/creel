import { memo, useEffect, useMemo, useRef, useState } from "react";
import Markdown, { type Components } from "react-markdown";
import gfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import { useStrings } from "./i18n";
import {
  isImageFile,
  isSvgFile,
  readImage,
  resolveRelativePath,
} from "./fs";

const SANITIZE_SCHEMA = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    "*": [...(defaultSchema.attributes?.["*"] ?? []), "align"],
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
  src?: string;
  alt?: string;
  title?: string;
  width?: string | number;
  height?: string | number;
};

function LocalImage({
  projectId,
  basePath,
  src,
  alt,
  title,
  width,
  height,
}: LocalImageProps) {
  const [dataUrl, setDataUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  const resolved = useMemo(() => {
    if (!src) return null;
    return resolveRelativePath(basePath, src);
  }, [basePath, src]);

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
      <span className="fvMdImgPlaceholder">{alt || resolved}</span>
    );
  }
  return (
    <span className="fvMdImgFallback" title={src}>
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
  onOpenFile: (relPath: string, line?: number) => void;
};

export const MarkdownPreview = memo(function MarkdownPreview({
  content,
  projectId,
  filePath,
  onOpenFile,
}: Props) {
  const s = useStrings();
  const scrollRef = useRef<HTMLDivElement>(null);

  const components = useMemo<Components>(
    () => ({
      img: ({ src, alt, title, width, height }) => (
        <LocalImage
          projectId={projectId}
          basePath={filePath}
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
              className="fileRefLink"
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
        if (href) {
          const resolved = resolveRelativePath(filePath, href);
          if (resolved) {
            return (
              <button
                type="button"
                className="fileRefLink"
                title={title || s.markdown.clickToPreview(resolved)}
                onClick={() => onOpenFile(resolved)}
              >
                {children}
              </button>
            );
          }
        }
        return <span title={title || href}>{children}</span>;
      },
      table: ({ children }) => (
        <div className="table">
          <table>{children}</table>
        </div>
      ),
    }),
    [projectId, filePath, onOpenFile, s],
  );

  return (
    <div className="fvMdScroll" ref={scrollRef}>
      <article className="fvMdBody reply">
        <Markdown
          remarkPlugins={[gfm]}
          rehypePlugins={[rehypeRaw, [rehypeSanitize, SANITIZE_SCHEMA]]}
          components={components}
        >
          {content}
        </Markdown>
      </article>
    </div>
  );
});
