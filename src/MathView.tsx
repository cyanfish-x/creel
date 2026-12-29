import { memo, useEffect, useState } from "react";
import { useStrings } from "./i18n";
import { MessageActions } from "./MessageActions";
import {
  getCachedMath,
  renderMath,
  renderMathSync,
  type MathRenderResult,
} from "./math";
import "./katex-woff2.css";
import "./math.css";

function useMathResult(code: string, displayMode: boolean): MathRenderResult | null {
  const [asyncState, setAsyncState] = useState<{
    code: string;
    displayMode: boolean;
    result: MathRenderResult;
  } | null>(null);

  const syncResult =
    getCachedMath(code, displayMode) ?? renderMathSync(code, displayMode);

  useEffect(() => {
    if (syncResult) return;
    let cancelled = false;
    void renderMath(code, displayMode)
      .then((res) => {
        if (!cancelled) setAsyncState({ code, displayMode, result: res });
      })
      .catch((err) => {
        if (!cancelled) {
          setAsyncState({
            code,
            displayMode,
            result: {
              ok: false,
              message: err instanceof Error ? err.message : String(err),
            },
          });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [code, displayMode, syncResult]);

  if (syncResult) return syncResult;
  if (
    asyncState &&
    asyncState.code === code &&
    asyncState.displayMode === displayMode
  ) {
    return asyncState.result;
  }
  return null;
}

export const MathInline = memo(function MathInline({
  code,
  live = false,
}: {
  code: string;
  live?: boolean;
}) {
  const s = useStrings();
  const result = useMathResult(code, false);

  if (result?.ok) {
    return (
      <span
        className="mathInline"
        dangerouslySetInnerHTML={{ __html: result.html }}
      />
    );
  }

  if (live || !result) {
    return <span className="mathInlineRaw">{code}</span>;
  }

  return (
    <span
      className="mathInlineFallback"
      title={result.message || s.markdown.mathRenderFailed}
    >
      {code}
    </span>
  );
});

export const MathBlock = memo(function MathBlock({
  code,
  live = false,
}: {
  code: string;
  live?: boolean;
}) {
  const s = useStrings();
  const result = useMathResult(code, true);

  if (result?.ok) {
    return (
      <div className="mathBlock">
        <div
          className="mathBlockCanvas"
          dangerouslySetInnerHTML={{ __html: result.html }}
        />
        <div className="mathBlockActions">
          <MessageActions text={code.trim()} label={s.markdown.copyFormula} />
        </div>
      </div>
    );
  }

  if (live || !result) {
    return (
      <div className="mathBlock">
        <div className="mathBlockRaw">{code}</div>
      </div>
    );
  }

  return (
    <div
      className="mathBlock mathBlockFallback"
      title={result.message || s.markdown.mathRenderFailed}
    >
      <div className="mathBlockRaw">{code}</div>
      <div className="mathBlockActions">
        <MessageActions text={code.trim()} label={s.markdown.copyFormula} />
      </div>
    </div>
  );
});
