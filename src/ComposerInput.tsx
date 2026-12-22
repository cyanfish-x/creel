import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import {
  Compartment,
  EditorState,
  Prec,
  RangeSetBuilder,
  StateEffect,
  type Extension,
} from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  ViewPlugin,
  type ViewUpdate,
  WidgetType,
  keymap,
  placeholder as cmPlaceholder,
} from "@codemirror/view";
import {
  defaultKeymap,
  history,
  historyKeymap,
} from "@codemirror/commands";
import { Icon } from "./Icon";
import { baseName, searchFiles } from "./fs";
import {
  findActiveMention,
  formatMentionToken,
  highlightText,
  splitMentions,
  type ActiveMention,
  type FileRef,
} from "./fileRef";
import "./mention.css";

export type ComposerInputHandle = {
  focus: () => void;
};

type Props = {
  value: string;
  placeholder: string;
  projectId: number;
  projectPath: string;
  recentFiles: string[];
  native: boolean;
  onChange: (value: string) => void;
  onSubmit: () => void;
  onOpenFile: (path: string, line?: number) => void;
};

const refreshMentionDecos = StateEffect.define<null>();

const FILE_ICON_PATH =
  "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6";

class MentionPillWidget extends WidgetType {
  constructor(
    readonly raw: string,
    readonly fileRef: FileRef,
    readonly onOpen: (path: string, line?: number) => void,
  ) {
    super();
  }

  eq(other: MentionPillWidget) {
    return (
      this.raw === other.raw &&
      this.fileRef.path === other.fileRef.path &&
      this.fileRef.line === other.fileRef.line
    );
  }

  toDOM() {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "mentionPill";
    btn.setAttribute("contenteditable", "false");
    btn.title = `${this.fileRef.path}${this.fileRef.line ? `:${this.fileRef.line}` : ""}（点击预览）`;

    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "1.9");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", FILE_ICON_PATH);
    svg.appendChild(path);

    const label = document.createElement("span");
    label.className = "mentionPillText";
    const name = baseName(this.fileRef.path);
    label.textContent = this.fileRef.line ? `${name}:${this.fileRef.line}` : name;

    btn.appendChild(svg);
    btn.appendChild(label);

    btn.addEventListener("mousedown", (e) => {
      e.preventDefault();
      e.stopPropagation();
    });
    btn.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      this.onOpen(this.fileRef.path, this.fileRef.line);
    });

    return btn;
  }

  ignoreEvent(event: Event) {
    return event.type === "click" || event.type === "mousedown";
  }
}

function buildMentionDecorations(
  view: EditorView,
  projectPath: string,
  onOpen: (path: string, line?: number) => void,
): DecorationSet {
  const text = view.state.doc.toString();
  if (!text.includes("@")) return Decoration.none;

  const sel = view.state.selection.main;
  const isEditingToken = (from: number, to: number) =>
    view.hasFocus && sel.empty && sel.head > from && sel.head <= to;

  const parts = splitMentions(text, projectPath);
  const builder = new RangeSetBuilder<Decoration>();
  let pos = 0;

  for (const part of parts) {
    if (typeof part === "string") {
      pos += part.length;
      continue;
    }
    const from = pos;
    const to = pos + part.raw.length;
    pos = to;
    // 光标正停在 @token 内时保持原文可编辑，离开或选中补全后再折叠成胶囊
    if (isEditingToken(from, to)) continue;
    builder.add(
      from,
      to,
      Decoration.replace({
        widget: new MentionPillWidget(part.raw, part.ref, onOpen),
        inclusive: false,
      }),
    );
  }
  return builder.finish();
}

export const ComposerInput = forwardRef<ComposerInputHandle, Props>(
  function ComposerInput(
    {
      value,
      placeholder,
      projectId,
      projectPath,
      recentFiles,
      native,
      onChange,
      onSubmit,
      onOpenFile,
    },
    ref,
  ) {
    const hostRef = useRef<HTMLDivElement>(null);
    const viewRef = useRef<EditorView | null>(null);
    const placeholderComp = useRef(new Compartment());
    const mentionListRef = useRef<HTMLDivElement>(null);
    const [mention, setMention] = useState<ActiveMention | null>(null);
    const [results, setResults] = useState<string[]>([]);
    const [loading, setLoading] = useState(false);
    const [error, setError] = useState("");
    const [activeIdx, setActiveIdx] = useState(0);
    const seqRef = useRef(0);

    const onChangeRef = useRef(onChange);
    onChangeRef.current = onChange;
    const onSubmitRef = useRef(onSubmit);
    onSubmitRef.current = onSubmit;
    const onOpenFileRef = useRef(onOpenFile);
    onOpenFileRef.current = onOpenFile;
    const projectPathRef = useRef(projectPath);
    projectPathRef.current = projectPath;

    const mentionRef = useRef<ActiveMention | null>(null);
    mentionRef.current = mention;
    const listRef = useRef<string[]>([]);
    const activeIdxRef = useRef(0);
    activeIdxRef.current = activeIdx;

    const trimmedQuery = mention?.query.trim() ?? "";
    const list = mention ? (trimmedQuery ? results : recentFiles) : [];
    listRef.current = list;

    function pickFile(relPath: string) {
      const view = viewRef.current;
      const cur = mentionRef.current;
      if (!view || !cur) return;
      const token = formatMentionToken(relPath);
      const after = view.state.doc.sliceString(cur.to, cur.to + 1);
      const insert = after && /\s/.test(after) ? token : `${token} `;
      const nextPos = cur.from + insert.length;
      view.dispatch({
        changes: { from: cur.from, to: cur.to, insert },
        selection: { anchor: nextPos },
        effects: refreshMentionDecos.of(null),
      });
      setMention(null);
      setResults([]);
      setError("");
      setActiveIdx(0);
      view.focus();
    }

    const pickFileRef = useRef(pickFile);
    pickFileRef.current = pickFile;

    useImperativeHandle(
      ref,
      () => ({
        focus() {
          viewRef.current?.focus();
        },
      }),
      [],
    );

    useEffect(() => {
      const host = hostRef.current;
      if (!host) return;

      const mentionPlugin = ViewPlugin.fromClass(
        class {
          decorations: DecorationSet;
          constructor(view: EditorView) {
            this.decorations = buildMentionDecorations(
              view,
              projectPathRef.current,
              (p, l) => onOpenFileRef.current(p, l),
            );
          }
          update(update: ViewUpdate) {
            if (
              update.docChanged ||
              update.selectionSet ||
              update.focusChanged ||
              update.transactions.some((tr) =>
                tr.effects.some((e) => e.is(refreshMentionDecos)),
              )
            ) {
              this.decorations = buildMentionDecorations(
                update.view,
                projectPathRef.current,
                (p, l) => onOpenFileRef.current(p, l),
              );
            }
          }
        },
        {
          decorations: (v) => v.decorations,
          provide: (plugin) =>
            EditorView.atomicRanges.of(
              (view) => view.plugin(plugin)?.decorations ?? Decoration.none,
            ),
        },
      );

      const syncExtension: Extension = EditorView.updateListener.of((update) => {
        if (update.docChanged) {
          onChangeRef.current(update.state.doc.toString());
        }
        if (update.docChanged || update.selectionSet || update.focusChanged) {
          if (!update.view.hasFocus) {
            return;
          }
          const sel = update.state.selection.main;
          if (!sel.empty) {
            setMention(null);
            return;
          }
          const next = findActiveMention(update.state.doc.toString(), sel.head);
          setMention((prev) => {
            if (!next && !prev) return prev;
            if (
              prev &&
              next &&
              prev.from === next.from &&
              prev.to === next.to &&
              prev.query === next.query
            ) {
              return prev;
            }
            return next;
          });
        }
      });

      const keyExtension = Prec.highest(
        keymap.of([
          {
            key: "ArrowDown",
            run: () => {
              if (!mentionRef.current || !listRef.current.length) return false;
              setActiveIdx((i) => Math.min(i + 1, listRef.current.length - 1));
              return true;
            },
          },
          {
            key: "ArrowUp",
            run: () => {
              if (!mentionRef.current || !listRef.current.length) return false;
              setActiveIdx((i) => Math.max(i - 1, 0));
              return true;
            },
          },
          {
            key: "Tab",
            run: () => {
              if (!mentionRef.current || !listRef.current.length) return false;
              const picked = listRef.current[activeIdxRef.current];
              if (!picked) return false;
              pickFileRef.current(picked);
              return true;
            },
          },
          {
            key: "Escape",
            run: () => {
              if (!mentionRef.current) return false;
              setMention(null);
              return true;
            },
          },
          {
            key: "Enter",
            run: (view) => {
              if (view.composing) return false;
              if (mentionRef.current && listRef.current.length) {
                const picked = listRef.current[activeIdxRef.current];
                if (picked) {
                  pickFileRef.current(picked);
                  return true;
                }
              }
              onSubmitRef.current();
              return true;
            },
          },
          {
            key: "Shift-Enter",
            run: (view) => {
              view.dispatch(view.state.replaceSelection("\n"));
              return true;
            },
          },
        ]),
      );

      const blurListener = EditorView.domEventHandlers({
        blur: () => {
          // 留出点击弹窗按钮的窗口期
          setTimeout(() => {
            if (!viewRef.current?.hasFocus) {
              setMention(null);
            }
          }, 120);
        },
      });

      const state = EditorState.create({
        doc: value,
        extensions: [
          history(),
          mentionPlugin,
          keyExtension,
          keymap.of([...defaultKeymap, ...historyKeymap]),
          EditorView.lineWrapping,
          placeholderComp.current.of([
            cmPlaceholder(placeholder),
            EditorView.contentAttributes.of({
              "aria-label": placeholder,
              role: "textbox",
              "aria-multiline": "true",
            }),
          ]),
          syncExtension,
          blurListener,
        ],
      });

      const view = new EditorView({ state, parent: host });
      viewRef.current = view;
      requestAnimationFrame(() => view.focus());

      return () => {
        view.destroy();
        viewRef.current = null;
      };
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    // 外部切换会话 / 发送清空草稿时同步到编辑器
    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      const cur = view.state.doc.toString();
      if (cur === value) return;
      view.dispatch({
        changes: { from: 0, to: cur.length, insert: value },
        selection: { anchor: value.length },
        effects: refreshMentionDecos.of(null),
      });
      setMention(null);
    }, [value]);

    // 项目路径变化时重绘 pill
    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      view.dispatch({ effects: refreshMentionDecos.of(null) });
    }, [projectPath]);

    // 切换 Agent 等场景下同步 placeholder 与 aria-label
    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      view.dispatch({
        effects: placeholderComp.current.reconfigure([
          cmPlaceholder(placeholder),
          EditorView.contentAttributes.of({
            "aria-label": placeholder,
            role: "textbox",
            "aria-multiline": "true",
          }),
        ]),
      });
    }, [placeholder]);

    // 键盘切换高亮项时确保其滚入可视区
    useEffect(() => {
      if (!mention) return;
      const el = mentionListRef.current?.querySelector<HTMLElement>(
        ".mentionItem.active",
      );
      el?.scrollIntoView({ block: "nearest" });
    }, [mention, activeIdx, list.length]);

    // 搜索项目文件
    useEffect(() => {
      if (!mention) {
        seqRef.current++;
        setLoading(false);
        setError("");
        setResults([]);
        return;
      }
      setActiveIdx(0);
      if (!trimmedQuery) {
        seqRef.current++;
        setLoading(false);
        setError("");
        setResults([]);
        return;
      }
      if (!native) {
        setLoading(false);
        setError("请在 Creel 桌面端搜索文件");
        setResults([]);
        return;
      }
      const id = ++seqRef.current;
      setLoading(true);
      const timer = setTimeout(() => {
        searchFiles(projectId, trimmedQuery, 30)
          .then((res) => {
            if (seqRef.current !== id) return;
            setResults(res.files);
            setActiveIdx(0);
            setError("");
          })
          .catch((err) => {
            if (seqRef.current !== id) return;
            setError(String(err));
            setResults([]);
          })
          .finally(() => {
            if (seqRef.current === id) setLoading(false);
          });
      }, 70);
      return () => clearTimeout(timer);
    }, [mention?.query, mention !== null, projectId, native, trimmedQuery]);

    return (
      <div className="composerInputWrap">
        {mention && (
          <div
            className="mentionPopup"
            role="listbox"
            aria-label="引用项目文件"
            onMouseDown={(e) => e.preventDefault()}
          >
            <div className="mentionHead">
              <span>{trimmedQuery ? "文件" : "最近打开"}</span>
              {loading && <small>搜索中…</small>}
            </div>
            <div className="mentionList" ref={mentionListRef}>
              {error ? (
                <div className="mentionEmpty">{error}</div>
              ) : list.length ? (
                list.map((relPath, i) => {
                  const name = baseName(relPath);
                  const dir = relPath.includes("/")
                    ? relPath.slice(0, relPath.lastIndexOf("/"))
                    : "";
                  const nameParts = highlightText(name, trimmedQuery);
                  const dirParts = highlightText(dir, trimmedQuery);
                  return (
                    <button
                      key={relPath}
                      type="button"
                      role="option"
                      aria-selected={i === activeIdx}
                      className={
                        i === activeIdx ? "mentionItem active" : "mentionItem"
                      }
                      onMouseEnter={() => setActiveIdx(i)}
                      onClick={() => pickFile(relPath)}
                    >
                      <Icon name="file" />
                      <span className="mentionName">
                        {nameParts.map((p, idx) =>
                          typeof p === "string" ? (
                            p
                          ) : (
                            <mark key={idx}>{p.match}</mark>
                          ),
                        )}
                      </span>
                      {dir && (
                        <span className="mentionDir clip">
                          {dirParts.map((p, idx) =>
                            typeof p === "string" ? (
                              p
                            ) : (
                              <mark key={idx}>{p.match}</mark>
                            ),
                          )}
                        </span>
                      )}
                    </button>
                  );
                })
              ) : (
                <div className="mentionEmpty">
                  {trimmedQuery
                    ? loading
                      ? "正在搜索文件…"
                      : "未找到匹配的文件"
                    : "继续输入关键词搜索项目文件"}
                </div>
              )}
            </div>
          </div>
        )}
        <div className="composerEditor" ref={hostRef} />
      </div>
    );
  },
);
