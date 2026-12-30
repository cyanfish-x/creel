import { gitCx, gitStyles } from "./gitStyles";
import { useEffect, useRef, useState } from "react";
import { formatError } from "./errors";
import { useI18n } from "./i18n";
import { git, type ConflictChoice, type ConflictInfo, type Operation, type Params } from "./git";

type Props = {
  project: number;
  path: string;
  revision: string;
  busy: boolean;
  act: (op: Operation, params?: Params) => void;
};

export function ConflictView({ project, path, revision, busy, act }: Props) {
  const { strings } = useI18n();
  const c = strings.git.conflictBlock;
  const [info, setInfo] = useState<ConflictInfo>();
  const [error, setError] = useState("");
  const targetKey = `${project}:${path}`;
  const prevTargetKey = useRef(targetKey);

  useEffect(() => {
    let active = true;
    if (prevTargetKey.current !== targetKey) {
      prevTargetKey.current = targetKey;
      setInfo(undefined);
    }
    setError("");
    git<ConflictInfo>(project, "conflicts", { path }).then(
      (data) => {
        if (active) setInfo(data);
      },
      (err) => {
        if (active) setError(formatError(err, strings.errors));
      },
    );
    return () => {
      active = false;
    };
  }, [project, path, revision, targetKey]);

  function resolveBlock(index: number, choice: ConflictChoice) {
    if (!info?.proof || busy) return;
    act("resolve", { path, mode: "block", index, choice, proof: info.proof });
  }

  function resolveFile(mode: "ours" | "theirs" | "delete" | "mark") {
    if (busy) return;
    act("resolve", { path, mode });
  }

  const isRebase = info?.operation === "rebase";
  const oursLabel = !info
    ? c.useOurs
    : info.hasOurs
      ? isRebase
        ? c.rebaseOurs
        : c.useOurs
      : isRebase
        ? c.rebaseOursDeleted
        : c.oursDeleted;
  const theirsLabel = !info
    ? c.useTheirs
    : info.hasTheirs
      ? isRebase
        ? c.rebaseTheirs
        : c.useTheirs
      : isRebase
        ? c.rebaseTheirsDeleted
        : c.theirsDeleted;

  const fallbackMessage =
    info && info.kind !== "text"
      ? {
          no_markers: c.noMarkers,
          missing: c.missing,
          binary: c.binary,
          too_large: c.tooLarge,
          malformed: c.malformed,
          unsupported: c.unsupported,
          submodule: c.submodule,
        }[info.kind]
      : "";

  return (
    <div className={gitCx("gitPatch gConflictPatch")}>
      <div className={gitCx("gConflictHead")}>
        <span className={gitCx("clip")} title={path}>
          {path}
        </span>
        {info?.code && <em className={gitCx("gConflictCode")}>{info.code}</em>}
      </div>
      {error && <div className={gitCx("gConflictNotice negative")}>{error}</div>}
      {!error && !info && <div className={gitCx("gConflictNotice")}>{c.loading}</div>}
      {!error && info && info.kind === "text" && (
        <>
          {isRebase && <div className={gitCx("gConflictNotice")}>{c.rebaseHint}</div>}
          {info.blocks.map((block) => (
            <div className={gitCx("gConflictBlock")} key={block.index}>
              <div className={gitCx("gConflictActions")}>
                {info.blocks.length > 1 && (
                  <span className={gitCx("gConflictIdx")}>
                    {c.blockLabel(block.index + 1, info.blocks.length)}
                  </span>
                )}
                <button
                  disabled={busy}
                  title={block.currentLabel || c.currentTag}
                  onClick={() => resolveBlock(block.index, "current")}
                >
                  {c.acceptCurrent}
                </button>
                <button
                  disabled={busy}
                  title={block.incomingLabel || c.incomingTag}
                  onClick={() => resolveBlock(block.index, "incoming")}
                >
                  {c.acceptIncoming}
                </button>
                <button
                  disabled={busy}
                  onClick={() => resolveBlock(block.index, "both")}
                >
                  {c.acceptBoth}
                </button>
              </div>
              <pre>
                {block.beforeContext.map((line, i) => (
                  <span className={gitCx("gCtx")} key={`b${i}`}>
                    {line || " "}
                  </span>
                ))}
                <span className={gitCx("gConflictTag current")}>
                  {c.currentTag}
                  {block.currentLabel ? ` · ${block.currentLabel}` : ""}
                </span>
                {block.currentLines.length ? (
                  block.currentLines.map((line, i) => (
                    <span className={gitCx("gCurrent")} key={`c${i}`}>
                      {line || " "}
                    </span>
                  ))
                ) : (
                  <span className={gitCx("gCurrent gEmpty")}> </span>
                )}
                {block.baseLines !== null && (
                  <>
                    <span className={gitCx("gConflictTag base")}>
                      {c.baseTag}
                      {block.baseLabel ? ` · ${block.baseLabel}` : ""}
                    </span>
                    {block.baseLines.length ? (
                      block.baseLines.map((line, i) => (
                        <span className={gitCx("gBase")} key={`o${i}`}>
                          {line || " "}
                        </span>
                      ))
                    ) : (
                      <span className={gitCx("gBase gEmpty")}> </span>
                    )}
                  </>
                )}
                <span className={gitCx("gConflictTag incoming")}>
                  {c.incomingTag}
                  {block.incomingLabel ? ` · ${block.incomingLabel}` : ""}
                </span>
                {block.incomingLines.length ? (
                  block.incomingLines.map((line, i) => (
                    <span className={gitCx("gIncoming")} key={`i${i}`}>
                      {line || " "}
                    </span>
                  ))
                ) : (
                  <span className={gitCx("gIncoming gEmpty")}> </span>
                )}
                {block.afterContext.map((line, i) => (
                  <span className={gitCx("gCtx")} key={`a${i}`}>
                    {line || " "}
                  </span>
                ))}
              </pre>
            </div>
          ))}
        </>
      )}
      {!error && info && info.kind !== "text" && (
        <div className={gitCx("gConflictFallback")}>
          <div className={gitCx("gConflictNotice")}>{fallbackMessage}</div>
          {info.kind !== "submodule" && (
            <div className={gitCx("gConflictActions")}>
              {info.kind === "no_markers" && (
                <button
                  className={gitCx("yes")}
                  disabled={busy}
                  onClick={() => resolveFile("mark")}
                >
                  {strings.git.markResolved}
                </button>
              )}
              {(info.hasOurs || info.hasTheirs) && (
                <>
                  <button disabled={busy} onClick={() => resolveFile("ours")}>
                    {oursLabel}
                  </button>
                  <button disabled={busy} onClick={() => resolveFile("theirs")}>
                    {theirsLabel}
                  </button>
                </>
              )}
              {info.kind === "missing" && (
                <button disabled={busy} onClick={() => resolveFile("delete")}>
                  {c.deleteFile}
                </button>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
