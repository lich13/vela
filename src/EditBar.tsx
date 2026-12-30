import { tr } from "./i18n";
import { useRef } from "react";
import { LoaderCircle } from "lucide-react";
import { useSaveShortcut } from "./config-file";
import type { Edit } from "./use-edit";

type Props = {
  edit: Pick<
    Edit<unknown>,
    "dirty" | "busy" | "failed" | "error" | "discard"
  >;
  disabled?: boolean;
  /** The id of the form it saves, where it does not stand in it. */
  form?: string;
};

function Bar({
  edit: { dirty, busy, failed, error, discard },
  disabled = false,
  form,
}: Props) {
  const save = useRef<HTMLButtonElement>(null);
  // Pressed as by hand, so that the browser checks the form's fields too. A
  // dialog over the page has nothing to do with what is edited under it.
  useSaveShortcut(
    !busy && !disabled,
    () => {
      if (!document.querySelector("dialog[open]")) save.current?.click();
    },
    // Of two forms on a page, the one that is being filled in.
    () => {
      const at = document.activeElement;
      const filled = at && "form" in at ? (at.form as HTMLFormElement | null) : null;
      return (
        !!filled &&
        filled !== save.current?.form &&
        [...filled.elements].some((part) => part.closest(".edit-bar"))
      );
    },
  );
  return (
    <footer className="edit-bar">
      <span className="edit-bar-note" role={error ? "alert" : undefined}>
        {error || tr`有未保存的修改`}
      </span>
      {(dirty || busy) && (
        <>
          <button
            type="button"
            className="secondary"
            disabled={busy}
            onClick={discard}
          >
            {tr`取消`}
          </button>
          <button
            ref={save}
            className="primary"
            form={form}
            disabled={busy || disabled}
          >
            {busy && <LoaderCircle size={14} className="spin" />}
            {failed ? tr`重试` : tr`保存`}
          </button>
        </>
      )}
    </footer>
  );
}

/**
 * What becomes of an edit, at the foot of what is edited: there once
 * something has been changed, and what went wrong with it. ⌘S saves it for as
 * long as it is there, and is left to another one where it is not.
 */
export default function EditBar(props: Props) {
  const { dirty, busy, error } = props.edit;
  return dirty || busy || error ? <Bar {...props} /> : null;
}
