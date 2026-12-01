import { EditorView } from "@codemirror/view";
import { act, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { beforeAll, expect, it, vi } from "vitest";
import CodeMirrorSurface from "./CodeMirrorSurface";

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
