import { useEffect, useRef } from "react";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import {
  bracketMatching,
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  StreamLanguage,
  syntaxHighlighting,
} from "@codemirror/language";
import { linter, lintGutter, type Diagnostic } from "@codemirror/lint";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import {
  Annotation,
  Compartment,
  EditorState,
  StateField,
  type Extension,
} from "@codemirror/state";
import {
  Decoration,
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  WidgetType,
  type DecorationSet,
} from "@codemirror/view";
import { createScanner, SyntaxKind } from "jsonc-parser";
import { sensitive } from "./claude-settings";
import { errorOf } from "./types";

const externalChange = Annotation.define<boolean>();
const MASK_TEXT = '"••••••••"';

type SecretRange = { from: number; to: number };
type JsonToken = {
  kind: SyntaxKind;
  offset: number;
  end: number;
  line: number;
  value: string;
};
type MaskedState = {
  ranges: SecretRange[];
  decorations: DecorationSet;
};

class Secret extends WidgetType {
  toDOM() {
    const span = document.createElement("span");
    span.className = "masked-secret";
    span.textContent = MASK_TEXT;
    span.setAttribute("aria-label", "已遮蔽凭据");
    return span;
  }
}

function scanJsonTokens(text: string): JsonToken[] {
  const scanner = createScanner(text, true);
  const tokens: JsonToken[] = [];
  for (;;) {
    const kind = scanner.scan();
    if (kind === SyntaxKind.EOF) break;
    const offset = scanner.getTokenOffset();
    const length = scanner.getTokenLength();
    tokens.push({
      kind,
      offset,
      end: offset + length,
      line: scanner.getTokenStartLine(),
      value:
        kind === SyntaxKind.StringLiteral || kind === SyntaxKind.Unknown
          ? scanner.getTokenValue()
          : "",
    });
  }
  return tokens;
}

/**
 * Scan the entire document token stream (including multi-root or syntax-error
 * JSON) so every sensitive property value is masked without stopping at the
 * first root value.
 */
function scanSecretRanges(text: string): SecretRange[] {
  const tokens = scanJsonTokens(text);
  const ranges: SecretRange[] = [];
  let i = 0;
  while (i < tokens.length) {
    const tok = tokens[i];
    if (
      (tok.kind === SyntaxKind.StringLiteral ||
        tok.kind === SyntaxKind.Unknown) &&
      tokens[i + 1]?.kind === SyntaxKind.ColonToken
    ) {
      i += 2;
      if (!sensitive([tok.value])) continue;
      const val = tokens[i];
      if (
        !val ||
        val.kind === SyntaxKind.CommaToken ||
        val.kind === SyntaxKind.CloseBraceToken ||
        val.kind === SyntaxKind.CloseBracketToken ||
        val.kind === SyntaxKind.ColonToken
      ) {
        continue;
      }
      if (
        val.kind === SyntaxKind.OpenBraceToken ||
        val.kind === SyntaxKind.OpenBracketToken
      ) {
        const start = val.offset;
        let end = val.end;
        const stack: SyntaxKind[] = [
          val.kind === SyntaxKind.OpenBraceToken
            ? SyntaxKind.CloseBraceToken
            : SyntaxKind.CloseBracketToken,
        ];
        i++;
        while (i < tokens.length && stack.length > 0) {
          const cur = tokens[i];
          if (cur.kind === SyntaxKind.OpenBraceToken) {
            stack.push(SyntaxKind.CloseBraceToken);
            end = cur.end;
            i++;
          } else if (cur.kind === SyntaxKind.OpenBracketToken) {
            stack.push(SyntaxKind.CloseBracketToken);
            end = cur.end;
            i++;
          } else if (
            cur.kind === SyntaxKind.CloseBraceToken ||
            cur.kind === SyntaxKind.CloseBracketToken
          ) {
            const match = stack.lastIndexOf(cur.kind);
            if (match === -1) break;
            stack.length = match;
            end = cur.end;
            i++;
          } else {
            end = cur.end;
            i++;
          }
        }
        if (end > start) ranges.push({ from: start, to: end });
        continue;
      }
      if (val.kind === SyntaxKind.Unknown) {
        const start = val.offset;
        let end = val.end;
        const line = val.line;
        i++;
        while (i < tokens.length) {
          const cur = tokens[i];
          if (
            cur.line !== line ||
            cur.kind === SyntaxKind.CommaToken ||
            cur.kind === SyntaxKind.CloseBraceToken ||
            cur.kind === SyntaxKind.CloseBracketToken ||
            cur.kind === SyntaxKind.OpenBraceToken ||
            cur.kind === SyntaxKind.OpenBracketToken ||
            cur.kind === SyntaxKind.ColonToken ||
            cur.kind === SyntaxKind.StringLiteral
          ) {
            break;
          }
          end = cur.end;
          i++;
        }
        if (end > start) ranges.push({ from: start, to: end });
        continue;
      }
      if (val.end > val.offset) ranges.push({ from: val.offset, to: val.end });
      i++;
      continue;
    }
    i++;
  }
  return ranges;
}

function buildMaskedState(state: EditorState): MaskedState {
  const ranges = scanSecretRanges(state.doc.toString());
  const decorations = Decoration.set(
    ranges.map(({ from, to }) =>
      Decoration.replace({ widget: new Secret() }).range(from, to),
    ),
    true,
  );
  return { ranges, decorations };
}

function sliceMasked(
  state: EditorState,
  ranges: readonly SecretRange[],
  from: number,
  to: number,
): { text: string; masked: boolean } {
  let out = "";
  let cursor = from;
  let masked = false;
  for (const r of ranges) {
    if (r.to <= cursor) continue;
    if (r.from >= to) break;
    if (r.from > cursor) out += state.sliceDoc(cursor, r.from);
    out += MASK_TEXT;
    masked = true;
    cursor = Math.min(to, r.to);
  }
  if (cursor < to) out += state.sliceDoc(cursor, to);
  return { text: out, masked };
}

function maskedClipboardPayload(
  state: EditorState,
  secretRanges: readonly SecretRange[],
): { text: string; ranges: { from: number; to: number }[] } | null {
  const content: string[] = [];
  const ranges: { from: number; to: number }[] = [];
  let masked = false;
  for (const range of state.selection.ranges) {
    if (!range.empty) {
      const part = sliceMasked(state, secretRanges, range.from, range.to);
      content.push(part.text);
      if (part.masked) masked = true;
      ranges.push({ from: range.from, to: range.to });
    }
  }
  if (!content.length) {
    let upto = -1;
    for (const { from } of state.selection.ranges) {
      const line = state.doc.lineAt(from);
      if (line.number > upto) {
        const part = sliceMasked(state, secretRanges, line.from, line.to);
        content.push(part.text);
        if (part.masked) masked = true;
        ranges.push({
          from: line.from,
          to: Math.min(state.doc.length, line.to + 1),
        });
      }
      upto = line.number;
    }
  }
  if (!masked) return null;
  return { text: content.join(state.lineBreak), ranges };
}

const maskedJsonField = StateField.define<MaskedState>({
  create: buildMaskedState,
  update: (value, tr) => (tr.docChanged ? buildMaskedState(tr.state) : value),
  provide: (field) => [
    EditorView.decorations.from(field, (s) => s.decorations),
    EditorView.atomicRanges.of((view) => view.state.field(field).decorations),
  ],
});

function handleMaskedClipboard(event: ClipboardEvent, view: EditorView): boolean {
  const state = view.state.field(maskedJsonField, false);
  if (!state || !state.ranges.length) return false;
  const payload = maskedClipboardPayload(view.state, state.ranges);
  if (!payload) return false;
  if (event.clipboardData) {
    event.clipboardData.clearData?.();
    event.clipboardData.setData("text/plain", payload.text);
  }
  if (
    event.type === "cut" &&
    !view.state.readOnly &&
    view.state.facet(EditorView.editable)
  ) {
    view.dispatch({
      changes: payload.ranges,
      scrollIntoView: true,
      userEvent: "delete.cut",
    });
  }
  return true;
}

function handleMaskedDragStart(_event: DragEvent, view: EditorView): boolean {
  const state = view.state.field(maskedJsonField, false);
  if (!state || !state.ranges.length) return false;
  const { from, to } = view.state.selection.main;
  if (from === to) return false;
  return sliceMasked(view.state, state.ranges, from, to).masked;
}

export const maskedJson: Extension = [
  maskedJsonField,
  EditorView.domEventHandlers({
    copy: handleMaskedClipboard,
    cut: handleMaskedClipboard,
    dragstart: handleMaskedDragStart,
  }),
];

async function loadLanguageExtension(
  mode: "json" | "toml" | "yaml",
): Promise<Extension> {
  if (mode === "json") {
    const { json } = await import("@codemirror/lang-json");
    return json();
  }
  if (mode === "toml") {
    const { toml } = await import("@codemirror/legacy-modes/mode/toml");
    return StreamLanguage.define(toml);
  }
  const { yaml } = await import("@codemirror/legacy-modes/mode/yaml");
  return StreamLanguage.define(yaml);
}

function buildTheme(theme: "light" | "dark", mode: "json" | "toml" | "yaml") {
  const isYaml = mode === "yaml";
  return EditorView.theme(
    {
      "&": {
        height: "100%",
        background: "var(--canvas)",
        color: "var(--ink)",
      },
      ".cm-scroller": {
        fontFamily: "ui-monospace, SFMono-Regular, Consolas, monospace",
        fontSize: "13px",
      },
      ".cm-gutters": {
        background: "var(--canvas)",
        color: "var(--muted)",
        borderRight: "1px solid var(--line)",
      },
      ".cm-activeLineGutter": {
        background: "var(--surface-subtle)",
        color: "var(--ink)",
      },
      ".cm-activeLine": {
        background: "var(--surface-highlight)",
      },
      ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection":
        {
          background:
            theme === "dark"
              ? "rgba(56, 189, 248, 0.24)"
              : "rgba(2, 132, 199, 0.18)",
        },
      ".cm-cursor, .cm-dropCursor": {
        borderLeftColor: "var(--ink)",
      },
      ".cm-content": {
        padding: isYaml ? "12px 0" : "16px 0",
        caretColor: "var(--ink)",
      },
      ...(isYaml ? {} : { ".cm-line": { padding: "0 16px" } }),
    },
    { dark: theme === "dark" },
  );
}

export type CodeMirrorSurfaceProps =
  | {
      mode: "yaml";
      ariaLabel: string;
      value: string;
      theme: "light" | "dark";
      editable: boolean;
      onChange: (value: string) => void;
    }
  | {
      mode: "json" | "toml";
      ariaLabel: string;
      value: string;
      theme: "light" | "dark";
      maskSecrets: boolean;
      onSave: () => void;
      validateText: (text: string) => Promise<void>;
      onChange: (value: string) => void;
    };

export default function CodeMirrorSurface(props: CodeMirrorSurfaceProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const viewRef = useRef<EditorView | null>(null);
  const compartmentsRef = useRef<{
    language: Compartment;
    theme: Compartment;
    editable: Compartment;
    mask: Compartment;
    aria: Compartment;
  } | null>(null);

  const onChangeRef = useRef(props.onChange);
  const onSaveRef = useRef(props.mode === "yaml" ? null : props.onSave);
  const validateRef = useRef(props.mode === "yaml" ? null : props.validateText);
  onChangeRef.current = props.onChange;
  onSaveRef.current = props.mode === "yaml" ? null : props.onSave;
  validateRef.current = props.mode === "yaml" ? null : props.validateText;

  const editable = props.mode === "yaml" ? props.editable : true;
  const maskSecrets = props.mode !== "yaml" && props.maskSecrets;

  useEffect(() => {
    const parent = hostRef.current;
    if (!parent) return;

    const compartments = {
      language: new Compartment(),
      theme: new Compartment(),
      editable: new Compartment(),
      mask: new Compartment(),
      aria: new Compartment(),
    };
    compartmentsRef.current = compartments;

    const isConfig = props.mode !== "yaml";
    const baseExtensions: Extension[] = [
      lineNumbers(),
      highlightActiveLineGutter(),
      history(),
      foldGutter(),
      drawSelection(),
      bracketMatching(),
      highlightActiveLine(),
      highlightSelectionMatches(),
      syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
      keymap.of([
        ...(isConfig
          ? [
              {
                key: "Mod-s",
                run: () => {
                  onSaveRef.current?.();
                  return true;
                },
              },
            ]
          : []),
        ...defaultKeymap,
        ...historyKeymap,
        ...searchKeymap,
        ...foldKeymap,
      ]),
      ...(isConfig
        ? [
            EditorView.lineWrapping,
            lintGutter(),
            linter(
              async (view) => {
                const validate = validateRef.current;
                if (!validate) return [];
                try {
                  await validate(view.state.doc.toString());
                  return [];
                } catch (e) {
                  const err = errorOf(e);
                  if (!err.line) return [];
                  const line = view.state.doc.line(
                    Math.min(Math.max(1, err.line), view.state.doc.lines),
                  );
                  const from = Math.min(
                    line.to,
                    line.from + Math.max(0, (err.column ?? 1) - 1),
                  );
                  return [
                    {
                      from,
                      to: Math.min(view.state.doc.length, from + 1),
                      severity: "error",
                      message: err.message,
                    },
                  ] as Diagnostic[];
                }
              },
              { delay: 450 },
            ),
          ]
        : []),
      compartments.language.of([]),
      compartments.theme.of(buildTheme(props.theme, props.mode)),
      compartments.editable.of(EditorView.editable.of(editable)),
      compartments.mask.of(
        props.mode === "json" && maskSecrets ? maskedJson : [],
      ),
      compartments.aria.of(
        EditorView.contentAttributes.of({ "aria-label": props.ariaLabel }),
      ),
      EditorView.updateListener.of((update) => {
        if (
          update.docChanged &&
          !update.transactions.some((tr) => tr.annotation(externalChange))
        ) {
          onChangeRef.current(update.state.doc.toString());
        }
      }),
    ];

    const view = new EditorView({
      state: EditorState.create({
        doc: props.value,
        extensions: baseExtensions,
      }),
      parent,
    });
    viewRef.current = view;

    return () => {
      viewRef.current = null;
      compartmentsRef.current = null;
      view.destroy();
    };
  }, [props.mode]);

  useEffect(() => {
    const view = viewRef.current;
    const compartments = compartmentsRef.current;
    if (!view || !compartments) return;
    let active = true;
    void loadLanguageExtension(props.mode).then((ext) => {
      if (active && viewRef.current === view) {
        view.dispatch({ effects: compartments.language.reconfigure(ext) });
      }
    });
    return () => {
      active = false;
    };
  }, [props.mode]);

  useEffect(() => {
    const view = viewRef.current;
    const compartments = compartmentsRef.current;
    if (!view || !compartments) return;
    view.dispatch({
      effects: [
        compartments.theme.reconfigure(buildTheme(props.theme, props.mode)),
        compartments.editable.reconfigure(EditorView.editable.of(editable)),
        compartments.mask.reconfigure(
          props.mode === "json" && maskSecrets ? maskedJson : [],
        ),
        compartments.aria.reconfigure(
          EditorView.contentAttributes.of({ "aria-label": props.ariaLabel }),
        ),
      ],
    });
  }, [props.theme, props.mode, editable, maskSecrets, props.ariaLabel]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    if (view.state.toText(props.value).eq(view.state.doc)) return;
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: props.value },
      annotations: externalChange.of(true),
    });
  }, [props.value]);

  return <div ref={hostRef} style={{ height: "100%" }} />;
}
