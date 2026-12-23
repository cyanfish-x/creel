import { useMemo, useState } from "react";
import parser from "gitdiff-parser";
import { Icon } from "./Icon";
import { normalizeAbsoluteFilePath } from "./fileRef";
import { pathSegments } from "./fs";
import type { DiffPayload } from "./dock";

type Props = {
  payload: DiffPayload;
  projectLabel: string;
  onOpenFile?: (path: string, line?: number, external?: boolean) => void;
};

export function DiffTab({ payload, projectLabel, onOpenFile }: Props) {
  const [copied, setCopied] = useState(false);

  const parsed = useMemo(() => {
    const raw = payload.diff?.trim();
    if (!raw) return { hunks: [], binary: false, empty: true };
    const normalized = raw.startsWith("diff --git ")
      ? raw
      : raw.startsWith("--- ")
        ? `diff --git a/file b/file\n${raw}`
        : `diff --git a/file b/file\n--- a/file\n+++ b/file\n${raw}`;
    const files = parser.parse(normalized);
    const binary = files.some((f) => f.isBinary);
    const hunks = files.flatMap((f) => f.hunks);
    return { hunks, binary, empty: false };
  }, [payload.diff]);

  const segments = pathSegments(payload.path);
  const isExternal = payload.inProject === false;
  const canOpenFile = Boolean(
    onOpenFile && (!isExternal || normalizeAbsoluteFilePath(payload.path)),
  );

  const firstNewLine = useMemo(() => {
    if (payload.line && payload.line > 0) return payload.line;
    for (const h of parsed.hunks) {
      for (const c of h.changes) {
        if (c.type === "insert") return c.lineNumber;
        if (c.type === "normal") return c.newLineNumber;
      }
      if (h.newStart > 0) return h.newStart;
    }
    return undefined;
  }, [payload.line, parsed.hunks]);

  async function copyDiff() {
    if (!payload.diff) return;
    try {
      await navigator.clipboard.writeText(payload.diff);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      // 忽略剪贴板权限错误
    }
  }

  return (
    <div className="fvRoot dvRoot">
      <div className="fvBar">
        <div className="fvCrumb clip" title={payload.path}>
          {payload.inProject !== false && (
            <span className="fvSeg muted">{projectLabel}</span>
          )}
          {segments.map((seg, idx) => (
            <span className="fvSeg" key={`${idx}-${seg}`}>
              {(payload.inProject !== false || idx > 0) && (
                <span className="fvSep">/</span>
              )}
              <span
                className={idx === segments.length - 1 ? "fvLeaf" : "muted"}
              >
                {seg}
              </span>
            </span>
          ))}
        </div>
        <div className="fvActions dvActions">
          {(payload.additions != null || payload.deletions != null) && (
            <span className="dvStats" aria-label="增删行数统计">
              {payload.additions != null && (
                <span className="dvAdd">+{payload.additions}</span>
              )}
              {payload.deletions != null && (
                <span className="dvDel">-{payload.deletions}</span>
              )}
            </span>
          )}
          {canOpenFile && (
            <button
              type="button"
              className="dvOpenBtn"
              title="打开最新文件"
              onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
            >
              <Icon name="file" />
              <span>打开文件</span>
            </button>
          )}
          {payload.diff && (
            <button
              type="button"
              className="fvIconBtn"
              title={copied ? "已复制差异" : "复制差异"}
              aria-label="复制差异"
              onClick={() => void copyDiff()}
            >
              <Icon name={copied ? "check" : "copy"} />
            </button>
          )}
        </div>
      </div>

      <div className="dvBody">
        {parsed.empty ? (
          <div className="fvState">
            <span>没有可展示的文本差异</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
              >
                打开最新文件
              </button>
            )}
          </div>
        ) : parsed.binary ? (
          <div className="fvState">
            <span>二进制文件变更，无法按文本对比</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, undefined, isExternal)}
              >
                预览文件
              </button>
            )}
          </div>
        ) : parsed.hunks.length === 0 ? (
          <pre className="dvRaw">{payload.diff}</pre>
        ) : (
          <div className="dvPatch" role="region" aria-label="文件差异内容">
            {parsed.hunks.map((hunk, hi) => (
              <div className="dvHunk" key={hi}>
                <div className="dvHunkHead">{hunk.content}</div>
                {hunk.changes.map((c, ci) => {
                  const oldNo =
                    c.type === "normal"
                      ? c.oldLineNumber
                      : c.type === "delete"
                        ? c.lineNumber
                        : null;
                  const newNo =
                    c.type === "normal"
                      ? c.newLineNumber
                      : c.type === "insert"
                        ? c.lineNumber
                        : null;
                  const mark =
                    c.type === "insert"
                      ? "+"
                      : c.type === "delete"
                        ? "−"
                        : " ";
                  return (
                    <div className={`dvLine ${c.type}`} key={ci}>
                      <span className="dvGutter" aria-hidden="true">
                        {oldNo ?? ""}
                      </span>
                      {canOpenFile && newNo != null ? (
                        <button
                          type="button"
                          className="dvGutter dvGutterBtn"
                          title={`在最新文件中跳转到第 ${newNo} 行`}
                          onClick={() => onOpenFile?.(payload.path, newNo, isExternal)}
                        >
                          {newNo}
                        </button>
                      ) : (
                        <span className="dvGutter" aria-hidden="true">
                          {newNo ?? ""}
                        </span>
                      )}
                      <span className="dvSign" aria-hidden="true">
                        {mark}
                      </span>
                      <span className="dvCode">{c.content}</span>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        )}
        {payload.truncated && (
          <div className="dvTruncated" role="status">
            <span>差异过长，仅展示前段变更</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
              >
                打开文件查看完整内容
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
