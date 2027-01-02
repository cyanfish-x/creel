import { useEffect, useRef, useState } from "react";
import { baseName } from "./fs";
import { splitMentions } from "./fileRef";
import { Icon } from "./Icon";
import { useStrings } from "./i18n";
import { MessageActions } from "./MessageActions";
import { Reply, type OpenDiffFn } from "./Reply";
import type { Turn } from "./chat";
import mentionStyles from "./mention.module.css";
import styles from "./subagentTab.module.css";

type OpenFileFn = (path: string, line?: number) => void;
type OpenUrlFn = (url: string) => void;

type Props = {
  agent?: string;
  turns: Turn[];
  live: boolean;
  projectPath?: string;
  onOpenFile?: OpenFileFn;
  onOpenUrl?: OpenUrlFn;
  onOpenDiff?: OpenDiffFn;
};

/**
 * 可复用的只读多轮对话流视图，复用主会话 `<Reply />` 与 `.questionBlock`/`.answerBlock` 样式，
 * 内置智能跟滚与「回到底部」浮钮，供右栏子 Agent 标签页使用。
 */
export function TurnStream({
  agent,
  turns,
  live,
  projectPath,
  onOpenFile,
  onOpenUrl,
  onOpenDiff,
}: Props) {
  const s = useStrings();
  const scrollRef = useRef<HTMLDivElement>(null);
  const followRef = useRef(true);
  const [away, setAway] = useState(false);

  useEffect(() => {
    if (!followRef.current) return;
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [turns, live]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
    const nearBottom = distance < 64;
    followRef.current = nearBottom;
    setAway(!nearBottom);
  };

  const scrollToBottom = () => {
    const el = scrollRef.current;
    if (!el) return;
    followRef.current = true;
    setAway(false);
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  return (
    <div className={styles.streamWrap}>
      <div
        ref={scrollRef}
        className={styles.streamScroll}
        onScroll={handleScroll}
      >
        <div className={styles.streamInner}>
          {turns.map((t, i) => {
            const isLastLive = live && i === turns.length - 1;
            const status = isLastLive ? "generating" : "";
            return (
              <section
                key={t.turnId || `sub-turn-${i}`}
                data-turn-index={i}
                className={styles.turnSection}
              >
                {t.question.trim() && (
                  <div className="questionBlock">
                    <div className="question">
                      <div className="questionText">
                        {(projectPath && onOpenFile
                          ? splitMentions(t.question, projectPath)
                          : [t.question]
                        ).map((part, idx) => {
                          if (typeof part === "string") return part;
                          const label = part.ref.line
                            ? `${baseName(part.ref.path)}:${part.ref.line}`
                            : baseName(part.ref.path);
                          const fullPath = `${part.ref.path}${part.ref.line ? `:${part.ref.line}` : ""}`;
                          return (
                            <button
                              key={`m-${idx}`}
                              type="button"
                              className={`${mentionStyles.mentionPill} mentionPill`}
                              title={s.markdown.clickToPreview(fullPath)}
                              onClick={() => onOpenFile?.(part.ref.path, part.ref.line)}
                            >
                              <Icon name="file" />
                              <span className={mentionStyles.mentionPillText}>{label}</span>
                            </button>
                          );
                        })}
                      </div>
                    </div>
                    <MessageActions
                      text={t.question}
                      ts={t.started}
                      fallbackTime={t.time}
                      label={s.reply.copyMessage}
                      align="right"
                    />
                  </div>
                )}
                {t.guidance?.map((text, j) => (
                  <div className="questionBlock" key={j}>
                    <div className="question">
                      <small>{s.main.steer}</small>
                      <div className="questionText">{text}</div>
                    </div>
                  </div>
                ))}
                <div className="answerBlock">
                  <Reply
                    agent={agent}
                    turn={t}
                    status={status}
                    projectPath={projectPath}
                    onOpenFile={onOpenFile}
                    onOpenUrl={onOpenUrl}
                    onOpenDiff={onOpenDiff}
                  />
                </div>
              </section>
            );
          })}
        </div>
      </div>
      {away && (
        <button
          type="button"
          className={styles.scrollBottomBtn}
          title={s.main.scrollBottom}
          aria-label={s.main.scrollBottom}
          onClick={scrollToBottom}
        >
          <Icon name="down" />
        </button>
      )}
    </div>
  );
}
