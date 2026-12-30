import { tr } from "./i18n";
import { ModalFrame } from "./Modal";
import { columnVisible, logColumns } from "./usage-log-columns";
import type { UsageSettings } from "./usage-types";

/** How the list of requests writes its figures, and which it has. */
export default function UsageListSettings({
  settings,
  change,
  close,
}: {
  settings: UsageSettings;
  /** Changes some of the settings, given what they are by then. */
  change: (change: (now: UsageSettings) => Partial<UsageSettings>) => void;
  close: () => void;
}) {
  return (
    <ModalFrame
      title={tr`列表设置`}
      close={close}
      backdrop
      className="modal usage-list-settings"
    >
      <div className="group">
        <label className="group-row">
          <span className="row-copy">{tr`精确数字`}</span>
          <span className="switch">
            <input
              type="checkbox"
              checked={settings.logNumberMode === "exact"}
              onChange={(e) => {
                const logNumberMode = e.target.checked ? "exact" : "compact";
                change(() => ({ logNumberMode }));
              }}
            />
          </span>
        </label>
      </div>
      <fieldset>
        <legend>{tr`显示的列`}</legend>
        {logColumns.map((column) => (
          <label key={column.id}>
            <input
              type="checkbox"
              disabled={column.id === "time"}
              checked={columnVisible(column.id, settings)}
              onChange={(e) => {
                const visible = e.target.checked;
                change(({ logColumns }) => ({
                  logColumns: { ...logColumns, [column.id]: visible },
                }));
              }}
            />
            {column.label}
          </label>
        ))}
      </fieldset>
      <div className="modal-actions">
        <button
          type="button"
          onClick={() => change(() => ({ logColumns: {} }))}
        >
          {tr`恢复默认列`}
        </button>
        <button type="button" className="primary" onClick={close}>
          {tr`完成`}
        </button>
      </div>
    </ModalFrame>
  );
}
