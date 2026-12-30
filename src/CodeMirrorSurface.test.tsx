import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { act, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { beforeAll, expect, it, vi } from "vitest";
import { sensitive } from "./claude-settings";
import CodeMirrorSurface, { maskedJsonBy } from "./CodeMirrorSurface";
import { piSecretKey } from "./pi-config";

// The masking the editor applies where no rule of its own is handed in.
const maskedJson = maskedJsonBy((key) => sensitive([key]));

beforeAll(() => {
  if (typeof Range !== "undefined") {
    Range.prototype.getClientRects ??= () =>
      ({
        length: 0,
        item: () => null,
        [Symbol.iterator]: function* () {},
      }) as unknown as DOMRectList;
    Range.prototype.getBoundingClientRect ??= () => new DOMRect(0, 0, 0, 0);
  }
});

it("mounts native EditorView with document-level secret masking and syncs external value changes without feedback loops", async () => {
  const onChange = vi.fn();
  const onSave = vi.fn();
  const initial = JSON.stringify(
    {
      model: "claude-opus-4-6",
      env: {
        ANTHROPIC_AUTH_TOKEN: "super-secret-value-\nmultiline-tail",
        ANTHROPIC_CUSTOM_HEADERS: "Authorization: Bearer custom-header-secret",
      },
    },
    null,
    2,
  );
  const { container, rerender } = render(
    <CodeMirrorSurface
      mode="json"
      ariaLabel="JSON 编辑器"
      value={initial}
      theme="dark"
      maskSecrets={true}
      onSave={onSave}
      validateText={async () => {}}
      onChange={onChange}
    />,
  );

  const content = screen.getByLabelText("JSON 编辑器");
  expect(content).toHaveClass("cm-content");
  const masked = screen.getAllByLabelText("已遮蔽凭据");
  expect(masked).toHaveLength(2);
  expect(masked[0]).toHaveClass("masked-secret");
  expect(container.textContent).not.toContain("super-secret-value");
  expect(container.textContent).not.toContain("custom-header-secret");
  expect(onChange).not.toHaveBeenCalled();

  const updated = JSON.stringify({ model: "claude-sonnet-4-6" }, null, 2);
  await act(async () => {
    rerender(
      <CodeMirrorSurface
        mode="json"
        ariaLabel="JSON 编辑器"
        value={updated}
        theme="light"
        maskSecrets={false}
        onSave={onSave}
        validateText={async () => {}}
        onChange={onChange}
      />,
    );
  });
  await waitFor(() => {
    expect(container.textContent).toContain("claude-sonnet-4-6");
  });
  expect(onChange).not.toHaveBeenCalled();
});

it("preserves cursor selection across CRLF value round-trips without full-document replacement", async () => {
  const seenChanges: string[] = [];
  function CrlfHost() {
    const [value, setValue] = useState('{\r\n  "model": "opus"\r\n}');
    return (
      <CodeMirrorSurface
        mode="json"
        ariaLabel="CRLF JSON 编辑器"
        value={value}
        theme="dark"
        maskSecrets={false}
        onSave={() => {}}
        validateText={async () => {}}
        onChange={(next) => {
          seenChanges.push(next);
          setValue(next.replace(/\r?\n/g, "\r\n"));
        }}
      />
    );
  }

  render(<CrlfHost />);
  const content = screen.getByLabelText("CRLF JSON 编辑器");
  const view = EditorView.findFromDOM(content)!;
  expect(view).not.toBeNull();
  const dispatchSpy = vi.spyOn(view, "dispatch");

  const insertAt = view.state.doc.toString().indexOf('"opus"') + 5;
  await act(async () => {
    view.dispatch({
      changes: { from: insertAt, to: insertAt, insert: "-4-6" },
      selection: { anchor: insertAt + 4 },
    });
  });

  const changeDispatches = dispatchSpy.mock.calls.filter(
    ([spec]) => spec && typeof spec === "object" && "changes" in spec && spec.changes !== undefined,
  );
  expect(changeDispatches).toHaveLength(1);
  expect(seenChanges).toEqual(['{\n  "model": "opus-4-6"\n}']);
  expect(view.state.doc.toString()).toBe('{\n  "model": "opus-4-6"\n}');
  expect(view.state.selection.main.head).toBe(insertAt + 4);
});

function fireClipboard(view: EditorView, type: "copy" | "cut") {
  const store = new Map<string, string>();
  const event = new Event(type, { bubbles: true, cancelable: true }) as ClipboardEvent;
  Object.defineProperty(event, "clipboardData", {
    value: {
      clearData: () => store.clear(),
      setData: (format: string, data: string) => store.set(format, data),
      getData: (format: string) => store.get(format) ?? "",
    },
  });
  view.contentDOM.dispatchEvent(event);
  return { text: store.get("text/plain") ?? null, prevented: event.defaultPrevented };
}

it("redacts masked JSON copy and cut across selections, empty-selection lines, multi-range and read-only views", async () => {
  const onChange = vi.fn();
  const initial = [
    "{",
    '  "model": "claude-opus-4-6",',
    '  "env": {',
    '    "ANTHROPIC_AUTH_TOKEN": "top-secret-token",',
    '    "ANTHROPIC_CUSTOM_HEADERS": "Authorization: Bearer secret-header\\nX-Org: secret-org"',
    "  }",
    "}",
  ].join("\n");

  render(
    <CodeMirrorSurface
      mode="json"
      ariaLabel="遮蔽剪贴板测试"
      value={initial}
      theme="dark"
      maskSecrets={true}
      onSave={() => {}}
      validateText={async () => {}}
      onChange={onChange}
    />,
  );
  const view = EditorView.findFromDOM(screen.getByLabelText("遮蔽剪贴板测试"))!;
  expect(view).not.toBeNull();

  // Full-document copy redacts both secrets without leaking plaintext.
  await act(async () => {
    view.dispatch({
      selection: { anchor: 0, head: view.state.doc.length },
    });
  });
  const fullCopy = fireClipboard(view, "copy");
  expect(fullCopy.prevented).toBe(true);
  expect(fullCopy.text).toContain('"ANTHROPIC_AUTH_TOKEN": "••••••••"');
  expect(fullCopy.text).toContain('"ANTHROPIC_CUSTOM_HEADERS": "••••••••"');
  expect(fullCopy.text).not.toContain("top-secret-token");
  expect(fullCopy.text).not.toContain("secret-header");
  expect(fullCopy.text).not.toContain("secret-org");
  expect(onChange).not.toHaveBeenCalled();

  // Partial selection intersecting the interior of a secret string redacts cleanly.
  const secretIdx = view.state.doc.toString().indexOf("secret-header");
  await act(async () => {
    view.dispatch({
      selection: { anchor: secretIdx, head: secretIdx + 10 },
    });
  });
  const partialCopy = fireClipboard(view, "copy");
  expect(partialCopy.prevented).toBe(true);
  expect(partialCopy.text).toBe('"••••••••"');

  // Empty-selection copy on a secret line copies the whole line redacted.
  const headerLine = view.state.doc.line(5);
  await act(async () => {
    view.dispatch({ selection: { anchor: headerLine.from } });
  });
  const lineCopy = fireClipboard(view, "copy");
  expect(lineCopy.prevented).toBe(true);
  expect(lineCopy.text).toBe('    "ANTHROPIC_CUSTOM_HEADERS": "••••••••"');
  expect(lineCopy.text).not.toContain("secret-header");

  // Empty-selection cut on a secret line writes redacted text AND removes the line.
  const tokenLine = view.state.doc.line(4);
  await act(async () => {
    view.dispatch({ selection: { anchor: tokenLine.from } });
  });
  const lineCut = fireClipboard(view, "cut");
  expect(lineCut.prevented).toBe(true);
  expect(lineCut.text).toBe('    "ANTHROPIC_AUTH_TOKEN": "••••••••",');
  expect(lineCut.text).not.toContain("top-secret-token");
  expect(view.state.doc.toString()).not.toContain("ANTHROPIC_AUTH_TOKEN");
  expect(onChange).toHaveBeenCalled();

  // Explicit range cut removes the exact selected range and redacts clipboard.
  const updatedHeaderLine = view.state.doc.line(4);
  await act(async () => {
    view.dispatch({
      selection: { anchor: updatedHeaderLine.from, head: updatedHeaderLine.to },
    });
  });
  const rangeCut = fireClipboard(view, "cut");
  expect(rangeCut.prevented).toBe(true);
  expect(rangeCut.text).toBe('    "ANTHROPIC_CUSTOM_HEADERS": "••••••••"');
  expect(rangeCut.text).not.toContain("secret-header");
  expect(view.state.doc.toString()).not.toContain("ANTHROPIC_CUSTOM_HEADERS");

  // Multi-range selection copy & cut (and non-editable cut) with maskedJson.
  const host = document.createElement("div");
  document.body.appendChild(host);
  const multiView = new EditorView({
    state: EditorState.create({
      doc: initial,
      extensions: [EditorState.allowMultipleSelections.of(true), maskedJson],
    }),
    parent: host,
  });
  try {
    const l2 = multiView.state.doc.line(2);
    const l4 = multiView.state.doc.line(4);
    const l5 = multiView.state.doc.line(5);
    multiView.dispatch({
      selection: EditorSelection.create([
        EditorSelection.range(l2.from, l2.to),
        EditorSelection.range(l4.from, l4.to),
        EditorSelection.range(l5.from, l5.to),
      ]),
    });
    const multiCopy = fireClipboard(multiView, "copy");
    expect(multiCopy.prevented).toBe(true);
    expect(multiCopy.text).toBe(
      [
        '  "model": "claude-opus-4-6",',
        '    "ANTHROPIC_AUTH_TOKEN": "••••••••",',
        '    "ANTHROPIC_CUSTOM_HEADERS": "••••••••"',
      ].join("\n"),
    );

    // Multi-range empty cursors on two secret lines: cut removes both and redacts both.
    multiView.dispatch({
      selection: EditorSelection.create([
        EditorSelection.cursor(l4.from),
        EditorSelection.cursor(l5.from),
      ]),
    });
    const multiLineCut = fireClipboard(multiView, "cut");
    expect(multiLineCut.prevented).toBe(true);
    expect(multiLineCut.text).toBe(
      [
        '    "ANTHROPIC_AUTH_TOKEN": "••••••••",',
        '    "ANTHROPIC_CUSTOM_HEADERS": "••••••••"',
      ].join("\n"),
    );
    expect(multiView.state.doc.toString()).not.toContain("top-secret-token");
    expect(multiView.state.doc.toString()).not.toContain("secret-header");
  } finally {
    multiView.destroy();
    host.remove();
  }

  // Read-only view cut still redacts clipboard and does NOT mutate the document.
  const roHost = document.createElement("div");
  document.body.appendChild(roHost);
  const roView = new EditorView({
    state: EditorState.create({
      doc: initial,
      extensions: [EditorView.editable.of(false), maskedJson],
    }),
    parent: roHost,
  });
  try {
    roView.dispatch({ selection: { anchor: 0, head: roView.state.doc.length } });
    const roCut = fireClipboard(roView, "cut");
    expect(roCut.prevented).toBe(true);
    expect(roCut.text).not.toContain("top-secret-token");
    expect(roCut.text).toContain('"••••••••"');
    expect(roView.state.doc.toString()).toBe(initial);
  } finally {
    roView.destroy();
    roHost.remove();
  }
});

it("masks secrets across multi-root and syntax-error JSON documents and blocks clipboard leaks", async () => {
  const malformed = [
    '{ "model": "opus", }',
    "}",
    "{",
    '  "env": {',
    '    "ANTHROPIC_CUSTOM_HEADERS": "Authorization: Bearer trailing-root-secret",',
    '    "ANTHROPIC_AUTH_TOKEN": raw_unquoted_token_secret,',
    '    "\\u0061piKey": "unicode-escaped-key-secret",',
    '    "credentials": { "nested": "unclosed-object-secret"',
  ].join("\n");

  const { container } = render(
    <CodeMirrorSurface
      mode="json"
      ariaLabel="畸形 JSON 遮蔽测试"
      value={malformed}
      theme="dark"
      maskSecrets={true}
      onSave={() => {}}
      validateText={async () => {}}
      onChange={() => {}}
    />,
  );
  const view = EditorView.findFromDOM(screen.getByLabelText("畸形 JSON 遮蔽测试"))!;
  expect(container.textContent).not.toContain("trailing-root-secret");
  expect(container.textContent).not.toContain("raw_unquoted_token_secret");
  expect(container.textContent).not.toContain("unicode-escaped-key-secret");
  expect(container.textContent).not.toContain("unclosed-object-secret");
  expect(screen.getAllByLabelText("已遮蔽凭据")).toHaveLength(4);

  await act(async () => {
    view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
  });
  const copied = fireClipboard(view, "copy");
  expect(copied.prevented).toBe(true);
  expect(copied.text).not.toContain("trailing-root-secret");
  expect(copied.text).not.toContain("raw_unquoted_token_secret");
  expect(copied.text).not.toContain("unicode-escaped-key-secret");
  expect(copied.text).not.toContain("unclosed-object-secret");
  expect(copied.text).toContain('"ANTHROPIC_CUSTOM_HEADERS": "••••••••"');
});

it("masks secrets across missing values, raw multiline strings, single-quoted/digit/keyword values, and double colons", async () => {
  const adversarial = [
    "{",
    '  "ANTHROPIC_AUTH_TOKEN":',
    '  "ANTHROPIC_API_KEY": "secret-after-missing-value",',
    "  'ANTHROPIC_CUSTOM_HEADERS': 'X-Org: single-quoted-colon, X-B: single-quoted-comma',",
    '  "ANTHROPIC_AUTH_TOKEN": 12345abc-digit-prefixed-secret,',
    '  "apiKey": true:keyword-prefixed-secret,',
    '  "password":: "double-colon-secret",',
    '  "token": raw_secret "model": "opus-visible",',
    '  "note": "plain line 1',
    'plain line 2", "ANTHROPIC_AUTH_TOKEN": "secret-after-nonsecret-multiline",',
    '  "ANTHROPIC_CUSTOM_HEADERS": "X-A: raw-multi-line-1',
    'X-B: raw-multi-line-2", "ANTHROPIC_API_KEY": "secret-after-secret-multiline",',
    '  "ANTHROPIC_AUTH_TOKEN": "forgotten-quote-secret',
    '  "keep": "visible-after-forgotten-quote",',
    '  "ANTHROPIC_CUSTOM_HEADERS": "X-C: unterminated-line-1',
    "X-D: unterminated-line-2",
    "}",
  ].join("\n");

  const { container } = render(
    <CodeMirrorSurface
      mode="json"
      ariaLabel="边界畸形 JSON 遮蔽测试"
      value={adversarial}
      theme="dark"
      maskSecrets={true}
      onSave={() => {}}
      validateText={async () => {}}
      onChange={() => {}}
    />,
  );
  const view = EditorView.findFromDOM(
    screen.getByLabelText("边界畸形 JSON 遮蔽测试"),
  )!;

  for (const leaked of [
    "secret-after-missing-value",
    "single-quoted-colon",
    "single-quoted-comma",
    "12345abc-digit-prefixed-secret",
    "digit-prefixed-secret",
    "keyword-prefixed-secret",
    "double-colon-secret",
    "raw_secret",
    "secret-after-nonsecret-multiline",
    "raw-multi-line-1",
    "raw-multi-line-2",
    "secret-after-secret-multiline",
    "forgotten-quote-secret",
    "unterminated-line-1",
    "unterminated-line-2",
  ]) {
    expect(container.textContent, leaked).not.toContain(leaked);
  }
  expect(container.textContent).toContain("opus-visible");
  expect(container.textContent).toContain("visible-after-forgotten-quote");

  await act(async () => {
    view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
  });
  const copied = fireClipboard(view, "copy");
  expect(copied.prevented).toBe(true);
  for (const leaked of [
    "secret-after-missing-value",
    "single-quoted-colon",
    "single-quoted-comma",
    "digit-prefixed-secret",
    "keyword-prefixed-secret",
    "double-colon-secret",
    "raw_secret",
    "secret-after-nonsecret-multiline",
    "raw-multi-line-1",
    "raw-multi-line-2",
    "secret-after-secret-multiline",
    "forgotten-quote-secret",
    "unterminated-line-1",
    "unterminated-line-2",
  ]) {
    expect(copied.text, leaked).not.toContain(leaked);
  }
  expect(copied.text).toContain('"model": "opus-visible"');
  expect(copied.text).toContain('"keep": "visible-after-forgotten-quote"');
});

it("handles empty-selection copy/cut across multi-line secret containers, multi-range dragstart, and mask toggling", async () => {
  const multiLineDoc = [
    "{",
    '  "credentials": {',
    '    "user": "alice-secret",',
    '    "note": "inner-secret-payload"',
    "  },",
    '  "model": "claude-opus-4-6"',
    "}",
  ].join("\n");

  const host = document.createElement("div");
  document.body.appendChild(host);
  const view = new EditorView({
    state: EditorState.create({
      doc: multiLineDoc,
      extensions: [EditorState.allowMultipleSelections.of(true), maskedJson],
    }),
    parent: host,
  });
  try {
    // Empty cursor on the opening line of a multi-line secret object copies the full visual line.
    const openLine = view.state.doc.line(2);
    const closeLine = view.state.doc.line(5);
    view.dispatch({ selection: { anchor: openLine.from } });
    const openCopy = fireClipboard(view, "copy");
    expect(openCopy.prevented).toBe(true);
    expect(openCopy.text).toBe('  "credentials": "••••••••",');
    expect(openCopy.text).not.toContain("alice-secret");
    expect(openCopy.text).not.toContain("inner-secret-payload");

    // Empty cursor on the closing line produces the exact same redacted visual line.
    view.dispatch({ selection: { anchor: closeLine.to } });
    const closeCopy = fireClipboard(view, "copy");
    expect(closeCopy.prevented).toBe(true);
    expect(closeCopy.text).toBe('  "credentials": "••••••••",');

    // Two empty cursors on opening and closing lines deduplicate cleanly and remove the whole container on cut.
    view.dispatch({
      selection: EditorSelection.create([
        EditorSelection.cursor(openLine.from),
        EditorSelection.cursor(closeLine.to),
      ]),
    });
    const containerCut = fireClipboard(view, "cut");
    expect(containerCut.prevented).toBe(true);
    expect(containerCut.text).toBe('  "credentials": "••••••••",');
    expect(view.state.doc.toString()).toBe(
      ['{', '  "model": "claude-opus-4-6"', '}'].join("\n"),
    );
    expect(view.state.doc.toString()).not.toContain("alice-secret");
    expect(view.state.doc.toString()).not.toContain("inner-secret-payload");

    // Multi-range dragstart is blocked even when selection.main is non-secret.
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: multiLineDoc },
    });
    const modelLine = view.state.doc.line(6);
    const credLine = view.state.doc.line(2);
    view.dispatch({
      selection: EditorSelection.create(
        [
          EditorSelection.range(credLine.from, view.state.doc.line(5).to),
          EditorSelection.range(modelLine.from, modelLine.to),
        ],
        1,
      ),
    });
    const drag = new Event("dragstart", { bubbles: true, cancelable: true });
    view.contentDOM.dispatchEvent(drag);
    expect(drag.defaultPrevented).toBe(true);
  } finally {
    view.destroy();
    host.remove();
  }

  // Toggling maskSecrets off allows plaintext copy; toggling back on restores redaction.
  const secretDoc = '{\n  "ANTHROPIC_AUTH_TOKEN": "toggle-secret-token"\n}';
  const { rerender } = render(
    <CodeMirrorSurface
      mode="json"
      ariaLabel="切换遮蔽剪贴板测试"
      value={secretDoc}
      theme="dark"
      maskSecrets={true}
      onSave={() => {}}
      validateText={async () => {}}
      onChange={() => {}}
    />,
  );
  const toggleView = EditorView.findFromDOM(
    screen.getByLabelText("切换遮蔽剪贴板测试"),
  )!;
  await act(async () => {
    toggleView.dispatch({
      selection: { anchor: 0, head: toggleView.state.doc.length },
    });
  });
  expect(fireClipboard(toggleView, "copy").text).toContain('"••••••••"');

  await act(async () => {
    rerender(
      <CodeMirrorSurface
        mode="json"
        ariaLabel="切换遮蔽剪贴板测试"
        value={secretDoc}
        theme="dark"
        maskSecrets={false}
        onSave={() => {}}
        validateText={async () => {}}
        onChange={() => {}}
      />,
    );
  });
  expect(toggleView.contentDOM.textContent).toContain("toggle-secret-token");
  expect(toggleView.contentDOM.querySelector(".masked-secret")).toBeNull();
  const unmaskedCopy = fireClipboard(toggleView, "copy");
  expect(unmaskedCopy.prevented).toBe(false);
  expect(unmaskedCopy.text).toBe(null);

  await act(async () => {
    rerender(
      <CodeMirrorSurface
        mode="json"
        ariaLabel="切换遮蔽剪贴板测试"
        value={secretDoc}
        theme="dark"
        maskSecrets={true}
        onSave={() => {}}
        validateText={async () => {}}
        onChange={() => {}}
      />,
    );
  });
  expect(toggleView.contentDOM.textContent).not.toContain("toggle-secret-token");
  const remaskedCopy = fireClipboard(toggleView, "copy");
  expect(remaskedCopy.prevented).toBe(true);
  expect(remaskedCopy.text).toContain('"••••••••"');
  expect(remaskedCopy.text).not.toContain("toggle-secret-token");
});

it("masks what a rule of the editor's own names, comments and all, and nothing more", () => {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const doc = [
    "{",
    "  // the relay",
    '  "providers": { "relay": {',
    '    "apiKey": "fixture-relay-key", // the key',
    '    "headers": { "X-Fixture": "fixture-header-value", },',
    '    "models": [{ "id": "fixture-model", "maxTokens": 8192 }],',
    "  } }",
    "}",
  ].join("\n");
  const view = new EditorView({
    state: EditorState.create({ doc, extensions: [maskedJsonBy(piSecretKey)] }),
    parent: host,
  });
  try {
    expect(maskedJsonBy(piSecretKey)).toBe(maskedJsonBy(piSecretKey));
    view.dispatch({ selection: EditorSelection.single(0, doc.length) });
    const copied = fireClipboard(view, "copy");
    expect(copied.prevented).toBe(true);
    expect(copied.text).not.toContain("fixture-relay-key");
    expect(copied.text).not.toContain("fixture-header-value");
    expect(copied.text).not.toContain("X-Fixture");
    expect(copied.text).toContain("// the relay");
    expect(copied.text).toContain('"fixture-model"');
    expect(copied.text).toContain("8192");
  } finally {
    view.destroy();
    host.remove();
  }
});

it("opens on the setting it is asked for, with the focus there", () => {
  render(
    <CodeMirrorSurface
      mode="toml"
      ariaLabel="TOML 编辑器"
      value={'model = "one"\r\n\r\n[features]\r\nfixture = true\r\n'}
      at={["features", "fixture"]}
      theme="dark"
      maskSecrets={false}
      onSave={() => {}}
      validateText={async () => {}}
      onChange={() => {}}
    />,
  );
  const content = screen.getByLabelText("TOML 编辑器");
  expect(content).toHaveFocus();
  const { state } = EditorView.findFromDOM(content)!;
  expect(state.doc.lineAt(state.selection.main.head).text).toBe(
    "fixture = true",
  );
});
