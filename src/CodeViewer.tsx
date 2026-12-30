import { useEffect, useImperativeHandle, useRef, forwardRef } from "react";
import { dockCx } from "./dockStyles";
import { Compartment, EditorState, RangeSetBuilder, StateEffect, StateField, type Extension } from "@codemirror/state";
import {
  Decoration,
  type DecorationSet,
  EditorView,
  ViewPlugin,
  type ViewUpdate,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  drawSelection,
  rectangularSelection,
} from "@codemirror/view";
import {
  HighlightStyle,
  bracketMatching,
  foldGutter,
  foldKeymap,
  syntaxHighlighting,
} from "@codemirror/language";
import {
  SearchQuery,
  findNext as cmFindNext,
  findPrevious as cmFindPrevious,
  getSearchQuery,
  highlightSelectionMatches,
  search,
  setSearchQuery,
} from "@codemirror/search";
import { defaultKeymap as coreDefaultKeymap } from "@codemirror/commands";
import { tags } from "@lezer/highlight";
import { javascript } from "@codemirror/lang-javascript";
import { rust } from "@codemirror/lang-rust";
import { json } from "@codemirror/lang-json";
import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { markdown } from "@codemirror/lang-markdown";
import { python } from "@codemirror/lang-python";
import { sql } from "@codemirror/lang-sql";
import { xml } from "@codemirror/lang-xml";
import { yaml } from "@codemirror/lang-yaml";
import { go } from "@codemirror/lang-go";

export type SearchOptions = {
  query: string;
  caseSensitive: boolean;
  wholeWord: boolean;
  regexp: boolean;
};

export type SearchStatus = {
  count: number;
  index: number;
  invalid?: boolean;
};

export type CodeViewerHandle = {
  applySearch: (opts: SearchOptions, jumpToFirst?: boolean) => SearchStatus;
  findNext: () => SearchStatus;
  findPrev: () => SearchStatus;
  clearSearch: () => void;
  jumpToLine: (line: number) => void;
};

type Props = {
  content: string;
  filePath: string;
  dark: boolean;
  onRequestSearch?: () => void;
};

function languageFor(path: string): Extension {
  const lower = path.toLowerCase();
  const ext = lower.includes(".") ? lower.slice(lower.lastIndexOf(".") + 1) : "";
  switch (ext) {
    case "ts":
    case "mts":
    case "cts":
      return javascript({ typescript: true });
    case "tsx":
      return javascript({ typescript: true, jsx: true });
    case "js":
    case "mjs":
    case "cjs":
      return javascript();
    case "jsx":
      return javascript({ jsx: true });
    case "rs":
      return rust();
    case "json":
    case "jsonc":
      return json();
    case "css":
    case "scss":
    case "less":
      return css();
    case "html":
    case "htm":
      return html();
    case "md":
    case "mdx":
    case "markdown":
      return markdown();
    case "py":
      return python();
    case "sql":
      return sql();
    case "xml":
    case "svg":
      return xml();
    case "yml":
    case "yaml":
      return yaml();
    case "go":
      return go();
    default:
      return [];
  }
}

const lightHighlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier], color: "#0b6e99" },
  { tag: [tags.string, tags.special(tags.string)], color: "#197a49" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "#7b8792", fontStyle: "italic" },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "#b45309" },
  { tag: [tags.typeName, tags.className, tags.namespace], color: "#6d28d9" },
  { tag: [tags.function(tags.variableName), tags.labelName], color: "#1d4ed8" },
  { tag: [tags.propertyName, tags.attributeName], color: "#087969" },
  { tag: [tags.tagName, tags.heading], color: "#be123c" },
  { tag: [tags.punctuation, tags.bracket], color: "#52606d" },
]);

const darkHighlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.operatorKeyword, tags.modifier], color: "#7cc4fa" },
  { tag: [tags.string, tags.special(tags.string)], color: "#a5d66b" },
  { tag: [tags.comment, tags.lineComment, tags.blockComment], color: "#7f8c98", fontStyle: "italic" },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "#f6ad55" },
  { tag: [tags.typeName, tags.className, tags.namespace], color: "#9ee6cf" },
  { tag: [tags.function(tags.variableName), tags.labelName], color: "#90cdf4" },
  { tag: [tags.propertyName, tags.attributeName], color: "#e2e8f0" },
  { tag: [tags.tagName, tags.heading], color: "#ff959b" },
  { tag: [tags.punctuation, tags.bracket], color: "#9aa5b1" },
]);

function themeExtension(dark: boolean): Extension {
  return [
    syntaxHighlighting(dark ? darkHighlight : lightHighlight),
    EditorView.theme(
      {
        "&": {
          height: "100%",
          backgroundColor: "var(--bg)",
          color: "var(--ink)",
          fontSize: "var(--fs-13)",
          fontFamily: "var(--font-mono)",
        },
        ".cm-scroller": {
          overflow: "auto",
          fontFamily: "inherit",
          lineHeight: "1.6",
        },
        ".cm-content": {
          padding: "10px 0",
        },
        ".cm-gutters": {
          backgroundColor: "var(--bg)",
          color: "var(--muted)",
          borderRight: "1px solid var(--line)",
          userSelect: "none",
        },
        ".cm-lineNumbers .cm-gutterElement": {
          padding: "0 4px 0 8px",
          minWidth: "24px",
        },
        ".cm-foldGutter .cm-gutterElement": {
          padding: "0 2px",
        },
        ".cm-activeLineGutter": {
          backgroundColor: "transparent",
          color: "var(--ink)",
        },
        ".cm-selectionBackground, ::selection": {
          backgroundColor: "color-mix(in srgb, var(--accent) 20%, transparent)",
        },
        ".cm-selectionMatch": {
          backgroundColor: dark ? "#ffffff18" : "#00000012",
          borderRadius: "2px",
        },
        ".cm-panels": {
          backgroundColor: "var(--panel)",
          color: "var(--ink)",
          borderTop: "1px solid var(--line)",
          borderBottom: "1px solid var(--line)",
        },
        ".cm-panel.cm-search": {
          padding: "6px 10px",
          display: "flex",
          flexWrap: "wrap",
          gap: "6px",
          alignItems: "center",
          fontSize: "var(--fs-12)",
        },
        ".cm-panel.cm-search input": {
          backgroundColor: "var(--bg)",
          color: "var(--ink)",
          border: "1px solid var(--line)",
          borderRadius: "6px",
          padding: "3px 8px",
        },
        ".cm-panel.cm-search button": {
          backgroundColor: "var(--soft)",
          color: "var(--ink)",
          border: "1px solid var(--line)",
          borderRadius: "6px",
          padding: "3px 8px",
          cursor: "pointer",
        },
        ".cm-panel.cm-search button[name='close']": {
          background: "transparent",
          border: "none",
          fontSize: "var(--fs-15)",
          padding: "0 4px",
        },
        ".cm-matchingBracket": {
          backgroundColor: "var(--active)",
          outline: "1px solid color-mix(in srgb, var(--accent) 30%, transparent)",
        },
        "&.cm-focused": {
          outline: "none",
        },
      },
      { dark },
    ),
  ];
}

const setCreelSearch = StateEffect.define<SearchQuery | null>();
const setCreelJumpLine = StateEffect.define<number | null>();

const creelJumpLineDeco = Decoration.line({ class: "cm-creelJumpLine" });

const creelJumpLineField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    let next = tr.docChanged ? value.map(tr.changes) : value;
    for (const e of tr.effects) {
      if (e.is(setCreelJumpLine)) {
        if (e.value == null || e.value < 1 || e.value > tr.state.doc.lines) {
          next = Decoration.none;
        } else {
          const line = tr.state.doc.line(e.value);
          next = Decoration.set([creelJumpLineDeco.range(line.from)]);
        }
      }
    }
    return next;
  },
  provide: (f) => EditorView.decorations.from(f),
});

const creelSearchField = StateField.define<SearchQuery | null>({
  create: () => null,
  update(value, tr) {
    for (const e of tr.effects) {
      if (e.is(setCreelSearch)) return e.value;
    }
    return value;
  },
});

const creelMatchMark = Decoration.mark({ class: "cm-searchMatch" });
const creelSelectedMatchMark = Decoration.mark({
  class: "cm-searchMatch cm-searchMatch-selected",
});

// @codemirror/search 内置高亮依赖内置面板打开（!panel 时返回 Decoration.none），
// 自建查找条时用独立 ViewPlugin 按当前 SearchQuery 绘制亮橙色高亮。
const creelSearchHighlighter = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = this.build(view);
    }
    update(update: ViewUpdate) {
      if (
        update.docChanged ||
        update.viewportChanged ||
        update.selectionSet ||
        update.startState.field(creelSearchField) !==
          update.state.field(creelSearchField)
      ) {
        this.decorations = this.build(update.view);
      }
    }
    build(view: EditorView): DecorationSet {
      const query = view.state.field(creelSearchField);
      if (!query || !query.search || !query.valid) return Decoration.none;
      const builder = new RangeSetBuilder<Decoration>();
      const sel = view.state.selection.ranges;
      for (const { from, to } of view.visibleRanges) {
        const cursor = query.getCursor(view.state, from, to);
        let next = cursor.next();
        let count = 0;
        while (!next.done && count < 2000) {
          const r = next.value;
          const isSelected = sel.some((s) => s.from === r.from && s.to === r.to);
          builder.add(
            r.from,
            r.to,
            isSelected ? creelSelectedMatchMark : creelMatchMark,
          );
          count++;
          next = cursor.next();
        }
      }
      return builder.finish();
    }
  },
  { decorations: (v) => v.decorations },
);

function measureMatches(view: EditorView, query: SearchQuery): SearchStatus {
  if (!query.search) return { count: 0, index: 0 };
  if (!query.valid) return { count: 0, index: 0, invalid: true };
  const cursor = query.getCursor(view.state);
  const selFrom = view.state.selection.main.from;
  const selTo = view.state.selection.main.to;
  let count = 0;
  let index = 0;
  let next = cursor.next();
  while (!next.done) {
    count++;
    if (next.value.from === selFrom && next.value.to === selTo) {
      index = count;
    }
    next = cursor.next();
    if (count > 5000) break;
  }
  return { count, index };
}

export const CodeViewer = forwardRef<CodeViewerHandle, Props>(
  function CodeViewer({ content, filePath, dark, onRequestSearch }, ref) {
    const hostRef = useRef<HTMLDivElement>(null);
    const viewRef = useRef<EditorView | null>(null);
    const themeComp = useRef(new Compartment());
    const langComp = useRef(new Compartment());
    const requestSearchRef = useRef(onRequestSearch);
    requestSearchRef.current = onRequestSearch;

    useImperativeHandle(
      ref,
      () => ({
        applySearch(opts, jumpToFirst = true) {
          const view = viewRef.current;
          if (!view) return { count: 0, index: 0 };
          const query = new SearchQuery({
            search: opts.query,
            caseSensitive: opts.caseSensitive,
            wholeWord: opts.wholeWord,
            regexp: opts.regexp,
          });
          view.dispatch({
            effects: [setSearchQuery.of(query), setCreelSearch.of(query)],
          });
          if (!query.search) return { count: 0, index: 0 };
          if (!query.valid) return { count: 0, index: 0, invalid: true };
          if (jumpToFirst) {
            const first = query.getCursor(view.state).next();
            if (!first.done) {
              view.dispatch({
                selection: { anchor: first.value.from, head: first.value.to },
                effects: EditorView.scrollIntoView(first.value.from, { y: "center" }),
              });
            }
          }
          return measureMatches(view, query);
        },
        findNext() {
          const view = viewRef.current;
          if (!view) return { count: 0, index: 0 };
          cmFindNext(view);
          return measureMatches(view, getSearchQuery(view.state));
        },
        findPrev() {
          const view = viewRef.current;
          if (!view) return { count: 0, index: 0 };
          cmFindPrevious(view);
          return measureMatches(view, getSearchQuery(view.state));
        },
        clearSearch() {
          const view = viewRef.current;
          if (!view) return;
          view.dispatch({
            effects: [
              setSearchQuery.of(new SearchQuery({ search: "" })),
              setCreelSearch.of(null),
            ],
          });
        },
        jumpToLine(line: number) {
          const view = viewRef.current;
          if (!view) return;
          const total = view.state.doc.lines;
          if (total <= 0) return;
          const clamped = Math.max(1, Math.min(total, Math.floor(line)));
          const info = view.state.doc.line(clamped);
          view.dispatch({
            selection: { anchor: info.from },
            effects: [
              setCreelJumpLine.of(clamped),
              EditorView.scrollIntoView(info.from, { y: "center" }),
            ],
          });
        },
      }),
      [],
    );

    useEffect(() => {
      const host = hostRef.current;
      if (!host) return;
      const state = EditorState.create({
        doc: content,
        extensions: [
          EditorState.readOnly.of(true),
          EditorView.editable.of(false),
          EditorView.lineWrapping,
          lineNumbers(),
          highlightActiveLineGutter(),
          foldGutter(),
          bracketMatching(),
          drawSelection(),
          rectangularSelection(),
          highlightSelectionMatches(),
          creelSearchField,
          creelSearchHighlighter,
          creelJumpLineField,
          search({ top: true }),
          keymap.of([
            {
              key: "Mod-f",
              run: () => {
                requestSearchRef.current?.();
                return true;
              },
            },
            ...coreDefaultKeymap,
            ...foldKeymap,
          ]),
          langComp.current.of(languageFor(filePath)),
          themeComp.current.of(themeExtension(dark)),
        ],
      });
      const view = new EditorView({ state, parent: host });
      viewRef.current = view;
      return () => {
        view.destroy();
        viewRef.current = null;
      };
      // 仅在挂载时创建实例；内容/语言/主题由下方 effect 增量更新以保持滚动与折叠状态
      // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      view.dispatch({
        effects: themeComp.current.reconfigure(themeExtension(dark)),
      });
    }, [dark]);

    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      view.dispatch({
        effects: langComp.current.reconfigure(languageFor(filePath)),
      });
    }, [filePath]);

    useEffect(() => {
      const view = viewRef.current;
      if (!view) return;
      const current = view.state.doc.toString();
      if (current === content) return;
      view.dispatch({
        changes: { from: 0, to: current.length, insert: content },
      });
    }, [content]);

    return <div className={dockCx("cmHost")} ref={hostRef} />;
  },
);
