import { tr } from "./i18n";
import { useEffect, useRef } from "react";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import {
  bracketMatching,
  defaultHighlightStyle,
  foldGutter,
  foldKeymap,
  HighlightStyle,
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
import { createScanner, ScanError, SyntaxKind } from "jsonc-parser";
import { sensitive, type Path } from "./claude-settings";
import { placeOf } from "./config-place";
import { errorOf } from "./types";

const externalChange = Annotation.define<boolean>();
const MASK_TEXT = '"••••••••"';
const MULTILINE_STOP_RE = /^\s*(?:"(?:\\.|[^"\\])*"\s*:|[}\]]|\/\/|\/\*)/;

type SecretRange = { from: number; to: number };
type JsonToken = {
  kind: SyntaxKind;
  offset: number;
  end: number;
  line: number;
  value: string;
  unterminated: boolean;
};
type MaskedState = {
  ranges: SecretRange[];
  decorations: DecorationSet;
};

class Secret extends WidgetType {
  eq() {
    return true;
  }
  toDOM() {
    const span = document.createElement("span");
    span.className = "masked-secret";
    span.textContent = MASK_TEXT;
    span.setAttribute("aria-label", tr`已遮蔽凭据`);
    return span;
  }
}

function findRawMultilineStringEnd(text: string, from: number): number | null {
  let pos = from;
  while (pos < text.length) {
    if (text[pos] === "\r" && text[pos + 1] === "\n") pos += 2;
    else if (text[pos] === "\r" || text[pos] === "\n") pos += 1;
    else return null;

    let lineEnd = pos;
    while (
      lineEnd < text.length &&
      text[lineEnd] !== "\n" &&
      text[lineEnd] !== "\r"
    ) {
      lineEnd++;
    }
    const lineText = text.slice(pos, lineEnd);
    if (MULTILINE_STOP_RE.test(lineText)) return null;

    for (let j = pos; j < lineEnd; j++) {
      if (text[j] === "\\") {
        j++;
        continue;
      }
      if (text[j] === '"') return j + 1;
    }
    pos = lineEnd;
  }
  return null;
}

function findRawMultilineContinuationEnd(text: string, from: number): number {
  let pos = from;
  let lastEnd = from;
  while (pos < text.length) {
    if (text[pos] === "\r" && text[pos + 1] === "\n") pos += 2;
    else if (text[pos] === "\r" || text[pos] === "\n") pos += 1;
    else break;

    let lineEnd = pos;
    while (
      lineEnd < text.length &&
      text[lineEnd] !== "\n" &&
      text[lineEnd] !== "\r"
    ) {
      lineEnd++;
    }
    const lineText = text.slice(pos, lineEnd);
    if (MULTILINE_STOP_RE.test(lineText)) break;
    if (lineText.trim().length > 0) lastEnd = lineEnd;
    pos = lineEnd;
  }
  return lastEnd;
}

function findSingleQuotedEnd(text: string, start: number): number | null {
  for (let pos = start + 1; pos < text.length; pos++) {
    const ch = text[pos];
    if (ch === "\n" || ch === "\r") return null;
    if (ch === "\\") {
      pos++;
      continue;
    }
    if (ch === "'") return pos + 1;
  }
  return null;
}

function scanJsonTokens(text: string): JsonToken[] {
  const scanner = createScanner(text, true);
  const tokens: JsonToken[] = [];
  let line = 0;
  let linePos = 0;
  const lineAt = (offset: number) => {
    while (linePos < offset) {
      const ch = text.charCodeAt(linePos);
      if (ch === 13) {
        line++;
        linePos += text.charCodeAt(linePos + 1) === 10 ? 2 : 1;
      } else if (ch === 10) {
        line++;
        linePos++;
      } else {
        linePos++;
      }
    }
    return line;
  };
  for (;;) {
    const kind = scanner.scan();
    if (kind === SyntaxKind.EOF) break;
    const offset = scanner.getTokenOffset();
    let end = offset + scanner.getTokenLength();
    const tokenLine = lineAt(offset);
    let unterminated = false;
    let value =
      kind === SyntaxKind.StringLiteral || kind === SyntaxKind.Unknown
        ? scanner.getTokenValue()
        : "";
    if (
      kind === SyntaxKind.StringLiteral &&
      scanner.getTokenError() === ScanError.UnexpectedEndOfString
    ) {
      const closedEnd = findRawMultilineStringEnd(text, end);
      if (closedEnd !== null) {
        end = closedEnd;
        value = text.slice(offset + 1, end - 1);
        scanner.setPosition(closedEnd);
      } else {
        unterminated = true;
      }
    }
    tokens.push({
      kind,
      offset,
      end,
      line: tokenLine,
      value,
      unterminated,
    });
  }
  return tokens;
}

/**
 * Scan the entire document token stream (including multi-root or syntax-error
 * JSON) so every sensitive property value is masked without stopping at the
 * first root value.
 */
function scanSecretRanges(
  text: string,
  secretKey: (key: string) => boolean,
): SecretRange[] {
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
      const colonLine = tokens[i + 1].line;
      const keyName =
        tok.kind === SyntaxKind.Unknown
          ? tok.value.replace(/^['"]+|['"]+$/g, "")
          : tok.value;
      i += 2;
      while (tokens[i]?.kind === SyntaxKind.ColonToken) i++;
      if (!secretKey(keyName)) continue;
      const val = tokens[i];
      if (
        !val ||
        val.kind === SyntaxKind.CommaToken ||
        val.kind === SyntaxKind.CloseBraceToken ||
        val.kind === SyntaxKind.CloseBracketToken
      ) {
        continue;
      }
      // Missing value before the next property key (e.g. `"KEY_A":\n"KEY_B": "secret"`):
      // do not consume the next key as a value, or its own secret value will stay unmasked.
      if (
        (val.kind === SyntaxKind.StringLiteral ||
          (val.kind === SyntaxKind.Unknown && val.line !== colonLine)) &&
        tokens[i + 1]?.kind === SyntaxKind.ColonToken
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
      if (val.kind === SyntaxKind.StringLiteral) {
        let end = val.end;
        i++;
        if (val.unterminated) {
          end = findRawMultilineContinuationEnd(text, end);
          while (i < tokens.length && tokens[i].offset < end) {
            if (tokens[i].end > end) end = tokens[i].end;
            i++;
          }
        }
        if (end > val.offset) ranges.push({ from: val.offset, to: end });
        continue;
      }
      if (val.kind === SyntaxKind.Unknown && text[val.offset] === "'") {
        const quoteEnd = findSingleQuotedEnd(text, val.offset);
        if (quoteEnd !== null) {
          let end = Math.max(val.end, quoteEnd);
          i++;
          while (i < tokens.length && tokens[i].offset < quoteEnd) {
            if (tokens[i].end > end) end = tokens[i].end;
            i++;
          }
          if (end > val.offset) ranges.push({ from: val.offset, to: end });
          continue;
        }
      }
      // Valid primitives stop immediately at `,` / `}` / `]` / newline; malformed
      // unquoted values (including digit- or keyword-prefixed tokens and colons)
      // stay masked through the end of the value on the same line.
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
          (cur.kind === SyntaxKind.StringLiteral &&
            tokens[i + 1]?.kind === SyntaxKind.ColonToken)
        ) {
          break;
        }
        end = cur.end;
        i++;
      }
      if (end > start) ranges.push({ from: start, to: end });
      continue;
    }
    i++;
  }
  return ranges;
}

function buildMaskedState(
  state: EditorState,
  secretKey: (key: string) => boolean,
): MaskedState {
  const ranges = scanSecretRanges(state.doc.toString(), secretKey);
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

function expandMaskedLineRange(
  state: EditorState,
  secretRanges: readonly SecretRange[],
  lineFrom: number,
  lineTo: number,
): { from: number; to: number; startLine: number; endLine: number } {
  let from = lineFrom;
  let to = lineTo;
  let changed = true;
  while (changed) {
    changed = false;
    for (const r of secretRanges) {
      if (r.to <= from) continue;
      if (r.from >= to) break;
      if (r.from < from) {
        from = state.doc.lineAt(r.from).from;
        changed = true;
      }
      if (r.to > to) {
        to = state.doc.lineAt(r.to).to;
        changed = true;
      }
    }
  }
  return {
    from,
    to,
    startLine: state.doc.lineAt(from).number,
    endLine: state.doc.lineAt(to).number,
  };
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
        const expanded = expandMaskedLineRange(
          state,
          secretRanges,
          line.from,
          line.to,
        );
        if (expanded.startLine > upto) {
          const part = sliceMasked(
            state,
            secretRanges,
            expanded.from,
            expanded.to,
          );
          content.push(part.text);
          if (part.masked) masked = true;
          ranges.push({
            from: expanded.from,
            to: Math.min(state.doc.length, expanded.to + 1),
          });
        }
        upto = Math.max(upto, expanded.endLine);
      }
    }
  }
  if (!masked) return null;
  return { text: content.join(state.lineBreak), ranges };
}

type MaskedField = StateField<MaskedState>;

function handleMaskedClipboard(
  field: MaskedField,
  event: ClipboardEvent,
  view: EditorView,
): boolean {
  const state = view.state.field(field, false);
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

function handleMaskedDragStart(
  field: MaskedField,
  event: DragEvent,
  view: EditorView,
): boolean {
  const state = view.state.field(field, false);
  if (!state || !state.ranges.length) return false;
  const target = event.target;
  if (target instanceof Element && target.closest(".masked-secret")) {
    return true;
  }
  return view.state.selection.ranges.some(
    (range) =>
      !range.empty &&
      sliceMasked(view.state, state.ranges, range.from, range.to).masked,
  );
}

const maskings = new Map<(key: string) => boolean, Extension>();
/**
 * Masks the value of every key `secretKey` names, in view and in what is
 * copied, cut or dragged out. One extension per rule, so a rule handed in
 * again leaves the editor as it is.
 */
export function maskedJsonBy(secretKey: (key: string) => boolean): Extension {
  let extension = maskings.get(secretKey);
  if (!extension) {
    const field: MaskedField = StateField.define<MaskedState>({
      create: (state) => buildMaskedState(state, secretKey),
      update: (value, tr) =>
        tr.docChanged ? buildMaskedState(tr.state, secretKey) : value,
      provide: (field) => [
        EditorView.decorations.from(field, (s) => s.decorations),
        EditorView.atomicRanges.of(
          (view) => view.state.field(field).decorations,
        ),
      ],
    });
    extension = [
      field,
      EditorView.domEventHandlers({
        copy: (event, view) => handleMaskedClipboard(field, event, view),
        cut: (event, view) => handleMaskedClipboard(field, event, view),
        dragstart: (event, view) => handleMaskedDragStart(field, event, view),
      }),
    ];
    maskings.set(secretKey, extension);
  }
  return extension;
}
const sensitiveKey = (key: string) => sensitive([key]);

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

/** CodeMirror's colours are for a light ground alone: these stand in for them. */
const tones: Record<string, string> = {
  "#404740": "var(--muted)", // punctuation of a list or a table
  "#940": "var(--muted)", // comments
  "#708": "var(--purple)", // keywords
  "#219": "var(--blue)", // switches
  "#164": "var(--teal)", // amounts
  "#a11": "var(--orange)", // text
  "#e40": "var(--pink)", // text in the other quotes
  "#256": "var(--purple)", // anchors
  "#f00": "var(--error)", // what cannot be read
};
const highlighting = HighlightStyle.define(
  defaultHighlightStyle.specs.map((spec) =>
    spec.color ? { ...spec, color: tones[spec.color] ?? "inherit" } : spec,
  ),
);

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
        fontFamily: "var(--font-mono)",
        fontSize: "var(--text-md)",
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
        background: "var(--active-line)",
      },
      ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection":
        {
          background: "var(--selection)",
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

export type CodeMirrorSurfaceProps = {
  /** The setting it opens on, in place of the top. */
  at?: Path;
} & (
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
      /** False shows the text without taking edits; editable where it is not said. */
      editable?: boolean;
      maskSecrets: boolean;
      /** Which keys' values are masked; keys `sensitive` names where not said. */
      secretKey?: (key: string) => boolean;
      onSave: () => void;
      validateText: (text: string) => Promise<void>;
      onChange: (value: string) => void;
    }
);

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

  const editable = props.editable ?? true;
  const maskSecrets = props.mode !== "yaml" && props.maskSecrets;
  const secretKey =
    (props.mode !== "yaml" && props.secretKey) || sensitiveKey;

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
      syntaxHighlighting(highlighting),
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
        props.mode === "json" && maskSecrets ? maskedJsonBy(secretKey) : [],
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
    initialConfigRef.current = true;
    if (props.at) {
      const { doc } = view.state;
      const at = placeOf(props.mode, doc.toString(), props.at);
      view.dispatch({
        selection: { anchor: at },
        effects: EditorView.scrollIntoView(at, { y: "center" }),
      });
      view.focus();
    }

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

  const initialConfigRef = useRef(true);
  useEffect(() => {
    const view = viewRef.current;
    const compartments = compartmentsRef.current;
    if (!view || !compartments) return;
    if (initialConfigRef.current) {
      initialConfigRef.current = false;
      return;
    }
    view.dispatch({
      effects: [
        compartments.theme.reconfigure(buildTheme(props.theme, props.mode)),
        compartments.editable.reconfigure(EditorView.editable.of(editable)),
        compartments.mask.reconfigure(
          props.mode === "json" && maskSecrets ? maskedJsonBy(secretKey) : [],
        ),
        compartments.aria.reconfigure(
          EditorView.contentAttributes.of({ "aria-label": props.ariaLabel }),
        ),
      ],
    });
  }, [
    props.theme,
    props.mode,
    editable,
    maskSecrets,
    secretKey,
    props.ariaLabel,
  ]);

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
