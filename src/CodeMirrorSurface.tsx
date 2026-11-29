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
import { parseTree, type Node } from "jsonc-parser";
import { sensitive } from "./claude-settings";
import { errorOf } from "./types";

const externalChange = Annotation.define<boolean>();

class Secret extends WidgetType {
  toDOM() {
    const span = document.createElement("span");
    span.className = "masked-secret";
    span.textContent = '"••••••••"';
    span.setAttribute("aria-label", "已遮蔽凭据");
    return span;
  }
}

function secretDecorations(state: EditorState): DecorationSet {
  const ranges: { from: number; to: number }[] = [];
  const visit = (node: Node) => {
    if (
      node.type === "property" &&
      sensitive([String(node.children?.[0].value)])
    ) {
      const value = node.children?.[1];
      if (value)
        ranges.push({ from: value.offset, to: value.offset + value.length });
    } else node.children?.forEach(visit);
  };
  const tree = parseTree(state.doc.toString());
  if (tree) visit(tree);
  return Decoration.set(
    ranges.map(({ from, to }) =>
      Decoration.replace({ widget: new Secret() }).range(from, to),
    ),
    true,
  );
}

const maskedJson = StateField.define<DecorationSet>({
  create: secretDecorations,
  update: (value, tr) => (tr.docChanged ? secretDecorations(tr.state) : value),
  provide: (field) => [
    EditorView.decorations.from(field),
    EditorView.atomicRanges.of((view) => view.state.field(field)),
  ],
});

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
