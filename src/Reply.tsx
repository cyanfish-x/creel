import { memo, useState } from "react";
import Markdown from "react-markdown";
import gfm from "remark-gfm";
import type { Turn } from "./chat";
import { Icon } from "./Icon";

export const TextBlock = memo(function TextBlock({ text }: { text: string }) {
  return (
    <Markdown
      remarkPlugins={[gfm]}
      skipHtml
      components={{
        img: ({ alt }) => <span>{alt}</span>,
        a: ({ children }) => <span>{children}</span>,
        table: ({ children }) => (
          <div className="table">
            <table>{children}</table>
          </div>
        ),
      }}
    >
      {text}
    </Markdown>
  );
});

const states: Record<string, string> = {
  pending: "等待中",
  in_progress: "执行中",
  completed: "已完成",
  failed: "失败",
};
export const Reply = memo(function Reply({ turn }: { turn: Turn }) {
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
        {(turn.blocks ?? [turn.reply]).map((b, i) =>
          typeof b === "string" ? (
            <TextBlock key={i} text={b} />
          ) : (
            <details key={i}>
              <summary>
                <Icon name="term" />
                {b.label || "工具调用"} {states[b.status ?? ""]}
                <Icon name="right" />
              </summary>
              {b.detail && <pre>{b.detail}</pre>}
            </details>
          ),
        )}
      </div>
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
