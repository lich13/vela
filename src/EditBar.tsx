import { tr } from "./i18n";
import { LoaderCircle } from "lucide-react";
import { confirmAction } from "./confirmation";
import type { Edit } from "./use-edit";

/**
 * What becomes of an edit, at the foot of what is edited: there once
 * something has been changed, and what went wrong with it.
 */
export default function EditBar({
  edit: { dirty, busy, failed, error, discard },
  disabled = false,
  form,
}: {
  edit: Pick<
    Edit<unknown>,
    "dirty" | "busy" | "failed" | "error" | "discard"
  >;
  disabled?: boolean;
  /** The id of the form it saves, where it does not stand in it. */
  form?: string;
}) {
  if (!dirty && !busy && !error) return null;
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
            onClick={async () => {
              if (await confirmAction(tr`放弃未保存的修改？`)) discard();
            }}
          >
            {tr`取消`}
          </button>
          <button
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
