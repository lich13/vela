import { tr } from "./i18n";
import { useState } from "react";
import { ListChecks } from "lucide-react";
import { changes, type Path } from "./claude-settings";
import Modal from "./Modal";
import { errorOf, type AppError } from "./types";

/**
 * What a JSON draft changes in its file: the button that asks, and the list
 * it opens. A draft that does not parse is `refuse`d instead.
 */
export function useChangesPreview(
  before: string | undefined,
  after: string,
  refuse: (error: AppError) => void,
  secret?: (path: Path) => boolean,
  jsonc?: boolean,
) {
  const [open, setOpen] = useState(false);
  let delta: ReturnType<typeof changes> = [];
  if (open && before !== undefined)
    try {
      delta = changes(before, after, secret, jsonc);
    } catch {
      /* Invalid drafts remain in the source editor. */
    }
  return {
    button: (
      <button
        className="icon-button"
        aria-label={tr`查看改动`}
        title={tr`查看改动`}
        onClick={() => {
          try {
            changes(before!, after, secret, jsonc);
            setOpen(true);
          } catch (e) {
            // Only a draft that does not parse fails here.
            refuse(errorOf(e));
          }
        }}
      >
        <ListChecks size={16} />
      </button>
    ),
    modal: open && (
      <Modal title={tr`配置改动`} close={() => setOpen(false)}>
        <div className="config-diff">
          {delta.map((d) => (
            <div key={d.path}>
              <strong>{d.path}</strong>
              <del>{d.before}</del>
              <ins>{d.after}</ins>
            </div>
          ))}
        </div>
      </Modal>
    ),
  };
}
