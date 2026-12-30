import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { useDraft } from "./drafts";
import { errorOf } from "./types";

/**
 * What has a name take the place of itself to be edited: a double click on it,
 * or F2 while it is focused. What is shown then is `NameInput`.
 */
export const renamedBy = (edit: () => void) => ({
  onDoubleClick: edit,
  onKeyDown: (e: KeyboardEvent) => {
    if (e.key !== "F2") return;
    e.preventDefault();
    edit();
  },
});

/**
 * A name being edited where it stands. Enter saves it, and so does going
 * elsewhere; Escape leaves it as it was, as does a name that is empty or the
 * same as when it was opened, whatever it is called by then. One that is
 * refused stays, with why; leaving that as it is drops it.
 */
export default function NameInput({
  value,
  label,
  maxLength,
  save,
  done,
}: {
  value: string;
  /** What is named, for who does not see it. */
  label: string;
  maxLength: number;
  save: (name: string) => Promise<unknown>;
  /** The name is shown again: it was saved, or left as it was. */
  done: () => void;
}) {
  const [from] = useState(value);
  const [text, setText] = useState(from);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const settled = useRef(false);
  const saving = useRef(false);
  useLayoutEffect(() => {
    input.current?.focus({ preventScroll: true });
    input.current?.select();
  }, []);
  const end = () => {
    settled.current = true;
    done();
  };
  const name = text.trim();
  /** Resolves to whether the name is as it is wanted. */
  const submit = async () => {
    if (settled.current || saving.current) return settled.current;
    if (!name || name === from) {
      end();
      return true;
    }
    saving.current = true;
    setBusy(true);
    setError("");
    try {
      await save(name);
      end();
      return true;
    } catch (e) {
      setError(errorOf(e).message);
      input.current?.focus({ preventScroll: true });
      return false;
    } finally {
      saving.current = false;
      setBusy(false);
    }
  };
  // The window may be asked to go elsewhere, or to restart, with this focused.
  useDraft({
    dirty: () =>
      !settled.current && !saving.current && !!name && name !== from,
    save: submit,
    discard: end,
  });
  return (
    <span className="name-input">
      <input
        ref={input}
        type="text"
        aria-label={label}
        aria-invalid={error ? true : undefined}
        maxLength={maxLength}
        value={text}
        readOnly={busy}
        spellCheck={false}
        onChange={(e) => {
          setText(e.target.value);
          setError("");
        }}
        onBlur={() => (error ? end() : void submit())}
        onKeyDown={(e) => {
          // Enter and Escape are a composition's own while a word is composed.
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          if (e.key === "Enter") void submit();
          else if (e.key !== "Escape") return;
          else if (!busy) end();
          e.preventDefault();
          e.stopPropagation();
        }}
      />
      {error && (
        <small className="error" role="alert">
          {error}
        </small>
      )}
    </span>
  );
}
