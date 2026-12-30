import { dockCx, dockStyles } from "./dockStyles";
import { useMemo, useState } from "react";
import parser from "gitdiff-parser";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { normalizeAbsoluteFilePath } from "./fileRef";
import { pathSegments } from "./fs";
import type { DiffPayload } from "./dock";

type Props = {
  payload: DiffPayload;
  projectLabel: string;
  onOpenFile?: (path: string, line?: number, external?: boolean) => void;
};

export function DiffTab({ payload, projectLabel, onOpenFile }: Props) {
  const s = useStrings();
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
    <div className={dockCx("fvRoot dvRoot")}>
      <div className={dockCx("fvBar")}>
        <div className={dockCx("fvCrumb clip")} title={payload.path}>
          {payload.inProject !== false && (
            <span className={dockCx("fvSeg muted")}>{projectLabel}</span>
          )}
          {segments.map((seg, idx) => (
            <span className={dockCx("fvSeg")} key={`${idx}-${seg}`}>
              {(payload.inProject !== false || idx > 0) && (
                <span className={dockCx("fvSep")}>/</span>
              )}
              <span
                className={dockCx(idx === segments.length - 1 ? "fvLeaf" : "muted")}
              >
                {seg}
              </span>
            </span>
          ))}
        </div>
        <div className={dockCx("fvActions dvActions")}>
          {(payload.additions != null || payload.deletions != null) && (
            <span className={dockCx("dvStats")} aria-label={s.diffTab.statsLabel}>
              {payload.additions != null && (
                <span className={dockCx("dvAdd")}>+{payload.additions}</span>
              )}
              {payload.deletions != null && (
                <span className={dockCx("dvDel")}>-{payload.deletions}</span>
              )}
            </span>
          )}
          {canOpenFile && (
            <button
              type="button"
              className={dockCx("dvOpenBtn")}
              title={s.diffTab.openLatest}
              onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
            >
              <Icon name="file" />
              <span>{s.diffTab.openFileBtn}</span>
            </button>
          )}
          {payload.diff && (
            <button
              type="button"
              className={dockCx("fvIconBtn")}
              title={copied ? s.diffTab.copiedDiff : s.diffTab.copyDiff}
              aria-label={s.diffTab.copyDiff}
              onClick={() => void copyDiff()}
            >
              <Icon name={copied ? "check" : "copy"} />
            </button>
          )}
        </div>
      </div>

      <div className={dockCx("dvBody")}>
        {parsed.empty ? (
          <div className={dockCx("fvState")}>
            <span>{s.diffTab.emptyDiff}</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
              >
                {s.diffTab.openLatest}
              </button>
            )}
          </div>
        ) : parsed.binary ? (
          <div className={dockCx("fvState")}>
            <span>{s.diffTab.binaryDiff}</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, undefined, isExternal)}
              >
                {s.diffTab.previewFile}
              </button>
            )}
          </div>
        ) : parsed.hunks.length === 0 ? (
          <pre className={dockCx("dvRaw")}>{payload.diff}</pre>
        ) : (
          <div className={dockCx("dvPatch")} role="region" aria-label={s.diffTab.regionLabel}>
            {parsed.hunks.map((hunk, hi) => (
              <div className={dockCx("dvHunk")} key={hi}>
                <div className={dockCx("dvHunkHead")}>{hunk.content}</div>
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
                    <div className={dockCx(`dvLine ${c.type}`)} key={ci}>
                      <span className={dockCx("dvGutter")} aria-hidden="true">
                        {oldNo ?? ""}
                      </span>
                      {canOpenFile && newNo != null ? (
                        <button
                          type="button"
                          className={dockCx("dvGutter dvGutterBtn")}
                          title={s.diffTab.jumpLine(newNo)}
                          onClick={() => onOpenFile?.(payload.path, newNo, isExternal)}
                        >
                          {newNo}
                        </button>
                      ) : (
                        <span className={dockCx("dvGutter")} aria-hidden="true">
                          {newNo ?? ""}
                        </span>
                      )}
                      <span className={dockCx("dvSign")} aria-hidden="true">
                        {mark}
                      </span>
                      <span className={dockCx("dvCode")}>{c.content}</span>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        )}
        {payload.truncated && (
          <div className={dockCx("dvTruncated")} role="status">
            <span>{s.diffTab.truncatedHint}</span>
            {canOpenFile && (
              <button
                type="button"
                onClick={() => onOpenFile?.(payload.path, firstNewLine, isExternal)}
              >
                {s.diffTab.openFull}
              </button>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
