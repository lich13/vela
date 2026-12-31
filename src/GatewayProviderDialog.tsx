import { tr } from "./i18n";
import { useCallback, useId, useRef, useState } from "react";
import { confirmAction } from "./confirmation";
import type { SaveProvider } from "./gateway-edit";
import Modal from "./Modal";
import type { FormTab } from "./provider-draft";
import ProviderForm from "./ProviderForm";
import Tabs, { type Tab } from "./Tabs";
import type { ClientId } from "./types";
import { useWindowDialog } from "./window-dialogs";

// What else is set of a provider needs one that is saved.
const TABS: Tab<FormTab>[] = [
  ["connection", tr`连接`],
  ["uses", tr`用途`],
];

/** Fills in a provider by hand and adds it. */
export default function GatewayProviderDialog({
  clientId,
  connectionMode,
  revision,
  platforms,
  close,
  added,
  save,
  notify,
  onDirtyChange,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  revision: string;
  /** The platforms the instance shows, of which others can be added to as well. */
  platforms: readonly ClientId[];
  close: () => void;
  /** Takes the provider that was added, once all of it is saved. */
  added: (id: string | undefined) => void;
  save: SaveProvider;
  notify: (text: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  const ids = useId();
  const [tab, setTab] = useState<FormTab>("connection");
  const [busy, setBusy] = useState(false);
  const dirty = useRef(false);
  const mark = useCallback(
    (value: boolean) => {
      dirty.current = value;
      onDirtyChange?.(value);
    },
    [onDirtyChange],
  );
  useWindowDialog(close, busy, () => dirty.current);
  const leave = async () => {
    if (
      !busy &&
      (!dirty.current || (await confirmAction(tr`放弃未保存的修改？`)))
    )
      close();
  };
  return (
    <Modal
      title={tr`添加供应商`}
      close={() => void leave()}
      busy={busy}
      className="provider-dialog"
    >
      <Tabs
        label={tr`供应商设置`}
        className="provider-tabs"
        tabs={TABS}
        shown={tab}
        onPick={setTab}
        ids={ids}
      />
      <div
        id={`${ids}-panel`}
        role="tabpanel"
        aria-labelledby={`${ids}-${tab}`}
      >
        <ProviderForm
          clientId={clientId}
          connectionMode={connectionMode}
          tab={tab}
          onTab={setTab}
          revision={revision}
          save={save}
          dialog={{
            platforms,
            notify,
            cancel: () => void leave(),
            added,
            onDirtyChange: mark,
            onBusyChange: setBusy,
          }}
        />
      </div>
    </Modal>
  );
}
