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
import { formatError } from "./errors";
import { useI18n } from "./i18n";
import { Icon, ICON_PATHS } from "./Icon";
import { baseName, searchFiles } from "./fs";
import {
  findActiveMention,
  formatMentionToken,
  highlightText,
  splitMentions,
  type ActiveMention,
  type FileRef,
} from "./fileRef";
import {
  commandIconName,
  filterSlashCommands,
  findActiveSlash,
  isSkillCommand,
  splitSlashCommands,
  type ActiveSlash,
  type SlashCommand,
} from "./slashCommand";
import { extractPastedImages } from "./attachments";
import styles from "./mention.module.css";

export type ComposerInputHandle = {
  focus: () => void;
  insertFile: (path: string) => void;
  trigger: (prefix: "@" | "/") => void;
};

type Props = {
  value: string;
  placeholder: string;
  projectId: number;
  projectPath: string;
  recentFiles: string[];
  native: boolean;
  disableMentions?: boolean;
  commands?: SlashCommand[];
  onChange: (value: string) => void;
  onSubmit: (immediate?: boolean) => void;
  onOpenFile: (path: string, line?: number) => void;
  onPasteImages?: (files: File[]) => void;
};

const refreshMentionDecos = StateEffect.define<null>();

function createIconSvg(name: string): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", ICON_PATHS[name] ?? ICON_PATHS.command);
  svg.appendChild(path);
  return svg;
}

class MentionPillWidget extends WidgetType {
  constructor(
    readonly raw: string,
    readonly fileRef: FileRef,
    readonly tooltip: string,
    readonly onOpen: (path: string, line?: number) => void,
  ) {
    super();
  }

  eq(other: MentionPillWidget) {
    return (
      this.raw === other.raw &&
      this.fileRef.path === other.fileRef.path &&
      this.fileRef.line === other.fileRef.line &&
      this.tooltip === other.tooltip
    );
  }

  toDOM() {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `${styles.mentionPill} mentionPill`;
    btn.setAttribute("contenteditable", "false");
    btn.title = this.tooltip;

    const svg = createIconSvg("file");

    const label = document.createElement("span");
    label.className = styles.mentionPillText;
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

class SlashPillWidget extends WidgetType {
  constructor(
    readonly raw: string,
    readonly cmd: SlashCommand,
    readonly iconName: string,
    readonly tooltip: string,
    readonly onOpen: (path: string) => void,
  ) {
    super();
  }

  eq(other: SlashPillWidget) {
    return (
      this.raw === other.raw &&
      this.cmd.name === other.cmd.name &&
      this.cmd.path === other.cmd.path &&
      this.cmd.displayName === other.cmd.displayName &&
      this.iconName === other.iconName &&
      this.tooltip === other.tooltip
    );
  }

  toDOM() {
    const canPreview = isSkillCommand(this.cmd) && Boolean(this.cmd.path);
    const el = canPreview
      ? document.createElement("button")
      : document.createElement("span");
    if (el instanceof HTMLButtonElement) {
      el.type = "button";
    }
    el.className = canPreview
      ? styles.skillPill
      : `${styles.skillPill} ${styles.isCommand}`;
    el.setAttribute("contenteditable", "false");
    if (this.tooltip) {
      el.title = this.tooltip;
    }

    const svg = createIconSvg(this.iconName);
    const label = document.createElement("span");
    label.className = styles.skillPillText;
    label.textContent = this.cmd.displayName || this.cmd.name;

    el.appendChild(svg);
    el.appendChild(label);

    if (canPreview && this.cmd.path) {
      const targetPath = this.cmd.path;
      el.addEventListener("mousedown", (e) => {
        e.preventDefault();
        e.stopPropagation();
      });
      el.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        this.onOpen(targetPath);
      });
    }

    return el;
  }

  ignoreEvent(event: Event) {
    if (!isSkillCommand(this.cmd) || !this.cmd.path) return false;
    return event.type === "click" || event.type === "mousedown";
  }
}

function buildComposerDecorations(
  view: EditorView,
  projectPath: string,
  disableMentions: boolean,
  commands: SlashCommand[],
  formatTooltip: (path: string) => string,
  onOpen: (path: string, line?: number) => void,
): DecorationSet {
  const text = view.state.doc.toString();
  const hasMention = !disableMentions && text.includes("@");
  const hasSlash = commands.length > 0 && text.includes("/");
  if (!hasMention && !hasSlash) return Decoration.none;

  const sel = view.state.selection.main;
  const isEditingToken = (from: number, to: number) =>
    view.hasFocus && sel.empty && sel.head > from && sel.head <= to;

  const builder = new RangeSetBuilder<Decoration>();
  const mentionParts = hasMention ? splitMentions(text, projectPath) : [text];
  let pos = 0;

  for (const part of mentionParts) {
    if (typeof part !== "string") {
      const from = pos;
      const to = pos + part.raw.length;
      pos = to;
      // 光标正停在 @token 内时保持原文可编辑，离开或选中补全后再折叠成胶囊
      if (isEditingToken(from, to)) continue;
      builder.add(
        from,
        to,
        Decoration.replace({
          widget: new MentionPillWidget(
            part.raw,
            part.ref,
            formatTooltip(
              `${part.ref.path}${part.ref.line ? `:${part.ref.line}` : ""}`,
            ),
            onOpen,
          ),
          inclusive: false,
        }),
      );
      continue;
    }

    if (!hasSlash || !part.includes("/")) {
      pos += part.length;
      continue;
    }

    // 仅对非 @mention 的纯文本片段扫描 /command 与 /skill，确保 RangeSetBuilder 严格递增且不重叠
    for (const sp of splitSlashCommands(part, commands)) {
      if (typeof sp === "string") {
        pos += sp.length;
        continue;
      }
      const from = pos;
      const to = pos + sp.raw.length;
      pos = to;
      if (isEditingToken(from, to)) continue;
      const cmd = sp.command;
      const tip =
        isSkillCommand(cmd) && cmd.path
          ? formatTooltip(cmd.path)
          : cmd.description || `/${cmd.name}`;
      builder.add(
        from,
        to,
        Decoration.replace({
          widget: new SlashPillWidget(
            sp.raw,
            cmd,
            commandIconName(cmd),
            tip,
            (p) => onOpen(p),
          ),
          inclusive: false,
        }),
      );
    }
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
      disableMentions = false,
      commands = [],
      onChange,
      onSubmit,
      onOpenFile,
      onPasteImages,
    },
    ref,
  ) {
    const hostRef = useRef<HTMLDivElement>(null);
    const viewRef = useRef<EditorView | null>(null);
    const placeholderComp = useRef(new Compartment());
    const mentionListRef = useRef<HTMLDivElement>(null);
    const [mention, setMention] = useState<ActiveMention | null>(null);
    const [slash, setSlash] = useState<ActiveSlash | null>(null);
    const [results, setResults] = useState<string[]>([]);
    const { locale, strings } = useI18n();
    const stringsRef = useRef(strings);
    stringsRef.current = strings;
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
    const onPasteImagesRef = useRef(onPasteImages);
    onPasteImagesRef.current = onPasteImages;
    const projectPathRef = useRef(projectPath);
    projectPathRef.current = projectPath;
    const disableMentionsRef = useRef(disableMentions);
    disableMentionsRef.current = disableMentions;
    const commandsRef = useRef(commands);
    commandsRef.current = commands;

    const mentionRef = useRef<ActiveMention | null>(null);
    mentionRef.current = mention;
    const slashRef = useRef<ActiveSlash | null>(null);
    slashRef.current = slash;
    const listRef = useRef<string[]>([]);
    const slashListRef = useRef<SlashCommand[]>([]);
    const activeIdxRef = useRef(0);
    activeIdxRef.current = activeIdx;

    const trimmedQuery = mention?.query.trim() ?? "";
    const list = mention ? (trimmedQuery ? results : recentFiles) : [];
    listRef.current = list;
    const slashList = slash ? filterSlashCommands(commands, slash.query) : [];
    slashListRef.current = slashList;

    function pickFile(relPath: string, cur: { from: number; to: number } | null = mentionRef.current) {
      const view = viewRef.current;
      if (!view || !cur) return;
      const fromMention = cur === mentionRef.current;
      const prev = cur.from && view.state.doc.sliceString(cur.from - 1, cur.from);
      const token = (prev && !/\s/.test(prev) ? " " : "") + formatMentionToken(relPath);
      const after = view.state.doc.sliceString(cur.to, cur.to + 1);
      const insert = after && /\s/.test(after) ? token : `${token} `;
      const nextPos = cur.from + insert.length;
      view.dispatch({
        changes: { from: cur.from, to: cur.to, insert },
        selection: { anchor: nextPos },
        effects: refreshMentionDecos.of(null),
      });
      if (fromMention) {
        setMention(null);
        setResults([]);
        setError("");
        setActiveIdx(0);
      }
      view.focus();
    }

    function pickCommand(cmd: SlashCommand) {
      const view = viewRef.current;
      const cur = slashRef.current;
      if (!view || !cur) return;
      const token = `/${cmd.name}`;
      const after = view.state.doc.sliceString(cur.to, cur.to + 1);
      const insert = after && /\s/.test(after) ? token : `${token} `;
      const nextPos = cur.from + insert.length;
      view.dispatch({
        changes: { from: cur.from, to: cur.to, insert },
        selection: { anchor: nextPos },
        effects: refreshMentionDecos.of(null),
      });
      setSlash(null);
      setActiveIdx(0);
      view.focus();
    }

    const pickFileRef = useRef(pickFile);
    pickFileRef.current = pickFile;
    const pickCommandRef = useRef(pickCommand);
    pickCommandRef.current = pickCommand;

    useImperativeHandle(
      ref,
      () => ({
        focus() {
          viewRef.current?.focus();
        },
        insertFile(path) {
          const selection = viewRef.current?.state.selection.main;
          if (!selection) return;
          // 从文件树或 Git 列表插入时始终追加在选区末尾，不覆盖用户已选中的草稿文本。
          pickFile(path, { from: selection.to, to: selection.to });
        },
        trigger(prefix: "@" | "/") {
          const view = viewRef.current;
          if (!view) return;
          const sel = view.state.selection.main;
          const prev =
            sel.from > 0
              ? view.state.doc.sliceString(sel.from - 1, sel.from)
              : "";
          const insert = prev && !/\s/.test(prev) ? ` ${prefix}` : prefix;
          const nextPos = sel.from + insert.length;
          view.dispatch({
            changes: { from: sel.from, to: sel.to, insert },
            selection: { anchor: nextPos },
            scrollIntoView: true,
          });
          view.focus();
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
            this.decorations = buildComposerDecorations(
              view,
              projectPathRef.current,
              disableMentionsRef.current,
              commandsRef.current,
              (p) => stringsRef.current.markdown.clickToPreview(p),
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
              this.decorations = buildComposerDecorations(
                update.view,
                projectPathRef.current,
                disableMentionsRef.current,
                commandsRef.current,
                (p) => stringsRef.current.markdown.clickToPreview(p),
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
          if (!update.view.hasFocus || update.view.composing) {
            return;
          }
          const sel = update.state.selection.main;
          if (!sel.empty) {
            setMention(null);
            setSlash(null);
            return;
          }
          const doc = update.state.doc.toString();
          const nextMention = disableMentionsRef.current
            ? null
            : findActiveMention(doc, sel.head);
          const nextSlash = findActiveSlash(doc, sel.head);
          // 两个触发器互斥，取离光标更近的一个。
          const useSlash =
            nextSlash !== null &&
            (nextMention === null || nextSlash.from >= nextMention.from);
          const resolvedMention = useSlash ? null : nextMention;
          const resolvedSlash = useSlash ? nextSlash : null;
          setMention((prev) => {
            if (!resolvedMention && !prev) return prev;
            if (
              prev &&
              resolvedMention &&
              prev.from === resolvedMention.from &&
              prev.to === resolvedMention.to &&
              prev.query === resolvedMention.query
            ) {
              return prev;
            }
            return resolvedMention;
          });
          setSlash((prev) => {
            if (!resolvedSlash && !prev) return prev;
            if (
              prev &&
              resolvedSlash &&
              prev.from === resolvedSlash.from &&
              prev.to === resolvedSlash.to &&
              prev.query === resolvedSlash.query
            ) {
              return prev;
            }
            return resolvedSlash;
          });
        }
      });

      const keyExtension = Prec.highest(
        keymap.of([
          {
            key: "ArrowDown",
            run: () => {
              const len = slashRef.current
                ? slashListRef.current.length
                : mentionRef.current
                  ? listRef.current.length
                  : 0;
              if (!len) return false;
              setActiveIdx((i) => Math.min(i + 1, len - 1));
              return true;
            },
          },
          {
            key: "ArrowUp",
            run: () => {
              const len = slashRef.current
                ? slashListRef.current.length
                : mentionRef.current
                  ? listRef.current.length
                  : 0;
              if (!len) return false;
              setActiveIdx((i) => Math.max(i - 1, 0));
              return true;
            },
          },
          {
            key: "Tab",
            run: () => {
              if (slashRef.current && slashListRef.current.length) {
                const picked =
                  slashListRef.current[activeIdxRef.current] ??
                  slashListRef.current[0];
                if (!picked) return false;
                pickCommandRef.current(picked);
                return true;
              }
              if (!mentionRef.current || !listRef.current.length) return false;
              const picked =
                listRef.current[activeIdxRef.current] ?? listRef.current[0];
              if (!picked) return false;
              pickFileRef.current(picked);
              return true;
            },
          },
          {
            key: "Escape",
            run: () => {
              if (!mentionRef.current && !slashRef.current) return false;
              setMention(null);
              setSlash(null);
              return true;
            },
          },
          {
            key: "Enter",
            run: (view) => {
              if (view.composing) return false;
              if (slashRef.current && slashListRef.current.length) {
                const picked =
                  slashListRef.current[activeIdxRef.current] ??
                  slashListRef.current[0];
                if (picked) {
                  pickCommandRef.current(picked);
                  return true;
                }
              }
              if (mentionRef.current && listRef.current.length) {
                const picked =
                  listRef.current[activeIdxRef.current] ?? listRef.current[0];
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
            key: "Ctrl-Enter",
            run: (view) => {
              if (view.composing) return false;
              onSubmitRef.current(true);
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
        paste: (event, view) => {
          if (view.composing || !onPasteImagesRef.current) return false;
          const images = extractPastedImages(event.clipboardData);
          if (!images.length) return false;
          event.preventDefault();
          onPasteImagesRef.current(images);
          return true;
        },
        blur: () => {
          // 留出点击弹窗按钮的窗口期
          setTimeout(() => {
            if (!viewRef.current?.hasFocus) {
              setMention(null);
              setSlash(null);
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
      setSlash(null);
    }, [value]);

    // 项目路径、禁用态、命令清单或语言变化时重绘胶囊（更新图标与 tooltip）
    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      if (disableMentions) setMention(null);
      view.dispatch({ effects: refreshMentionDecos.of(null) });
    }, [projectPath, disableMentions, commands, locale]);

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
      if (!mention && !slash) return;
      const el = mentionListRef.current?.querySelector<HTMLElement>(
        `.${styles.mentionItem}.${styles.active}`,
      );
      el?.scrollIntoView({ block: "nearest" });
    }, [mention, slash, activeIdx, list.length, slashList.length]);

    useEffect(() => {
      if (slash) setActiveIdx(0);
    }, [slash?.query, slash !== null]);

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
        setError(strings.composer.desktopSearchOnly);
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
            setError(formatError(err, stringsRef.current.errors));
            setResults([]);
          })
          .finally(() => {
            if (seqRef.current === id) setLoading(false);
          });
      }, 70);
      return () => clearTimeout(timer);
    }, [mention?.query, mention !== null, projectId, native, trimmedQuery]);

    return (
      <div className={styles.composerInputWrap}>
        {slash && (
          <div
            className={styles.mentionPopup}
            role="listbox"
            aria-label={strings.composer.slashAria}
            onMouseDown={(e) => e.preventDefault()}
          >
            <div className={styles.mentionHead}>
              <span>{strings.composer.slashTitle}</span>
              {slashList.length > 0 && <small>{slashList.length}</small>}
            </div>
            <div className={styles.mentionList} ref={mentionListRef}>
              {slashList.length ? (
                slashList.map((cmd, i) => {
                  const title = cmd.displayName || cmd.name;
                  const desc = cmd.description;
                  return (
                    <button
                      key={`${cmd.path ?? cmd.name}-${i}`}
                      type="button"
                      role="option"
                      aria-selected={i === activeIdx}
                      className={
                        i === activeIdx
                          ? `${styles.mentionItem} ${styles.active}`
                          : styles.mentionItem
                      }
                      onMouseEnter={() => setActiveIdx(i)}
                      onClick={() => pickCommand(cmd)}
                    >
                      <Icon name={commandIconName(cmd)} />
                      <span className={styles.mentionName}>
                        {highlightText(title, slash.query).map((p, idx) =>
                          typeof p === "string" ? (
                            p
                          ) : (
                            <mark key={idx}>{p.match}</mark>
                          ),
                        )}
                      </span>
                      {desc && <span className={`${styles.mentionDir} clip`}>{desc}</span>}
                    </button>
                  );
                })
              ) : (
                <div className={styles.mentionEmpty}>
                  {commands.length
                    ? strings.composer.slashNoMatches
                    : native
                      ? strings.composer.slashEmpty
                      : strings.composer.slashDesktopOnly}
                </div>
              )}
            </div>
          </div>
        )}
        {mention && !slash && (
          <div
            className={styles.mentionPopup}
            role="listbox"
            aria-label={strings.composer.mentionAria}
            onMouseDown={(e) => e.preventDefault()}
          >
            <div className={styles.mentionHead}>
              <span>
                {trimmedQuery
                  ? strings.composer.mentionFiles
                  : strings.composer.mentionRecent}
              </span>
              {loading && <small>{strings.composer.searching}</small>}
            </div>
            <div className={styles.mentionList} ref={mentionListRef}>
              {error ? (
                <div className={styles.mentionEmpty}>{error}</div>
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
                        i === activeIdx
                          ? `${styles.mentionItem} ${styles.active}`
                          : styles.mentionItem
                      }
                      onMouseEnter={() => setActiveIdx(i)}
                      onClick={() => pickFile(relPath)}
                    >
                      <Icon name="file" />
                      <span className={styles.mentionName}>
                        {nameParts.map((p, idx) =>
                          typeof p === "string" ? (
                            p
                          ) : (
                            <mark key={idx}>{p.match}</mark>
                          ),
                        )}
                      </span>
                      {dir && (
                        <span className={`${styles.mentionDir} clip`}>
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
                <div className={styles.mentionEmpty}>
                  {trimmedQuery
                    ? loading
                      ? strings.composer.searchingFiles
                      : strings.composer.noMatchingFiles
                    : strings.composer.keepTyping}
                </div>
              )}
            </div>
          </div>
        )}
        <div className={`${styles.composerEditor} composerEditor`} ref={hostRef} />
      </div>
    );
  },
);
