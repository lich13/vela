import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { ClientId, GatewayAccounts, GatewayState, Provider } from "./types";
import type { GatewayEdit } from "./bridge-contracts";
import type { EditRevision } from "./gateway-edit";
import Modal from "./Modal";
import Tabs, { type Tab } from "./Tabs";
import { confirmAction, confirmSave } from "./confirmation";
import ProviderSettings from "./ProviderSettings";
import ClaudeModelMapping from "./ClaudeModelMapping";
import ProviderEndpoints from "./ProviderEndpoints";
import type { FormTab } from "./provider-draft";
import ProviderForm from "./ProviderForm";
import { useWindowDialog } from "./window-dialogs";

export type ProviderTab = FormTab | "whitelist" | "modelMap" | "endpoints";
type ProviderDialog = { kind: "provider"; item?: Provider; tab?: ProviderTab };
const isFormTab = (tab: ProviderTab): tab is FormTab =>
  tab === "connection" || tab === "uses" || tab === "reliability";

export default function GatewayDialog({
  clientId,
  connectionMode,
  dialog,
  accounts,
  runtime = dialog.item,
  revision,
  disabled,
  close,
  save,
  update,
  notify,
  onDirtyChange,
}: {
  clientId: ClientId;
  connectionMode: "bearer" | "apiKey";
  dialog: ProviderDialog;
  /** What the instance offers to add as an account. */
  accounts?: GatewayAccounts;
  /** The provider as the gateway reports it now; `dialog.item` is as opened. */
  runtime?: Provider;
  revision: string;
  disabled?: boolean;
  close: () => void;
  save: (
    p: GatewayEdit,
    revision: EditRevision,
  ) => Promise<GatewayState | undefined>;
  update: (state: GatewayState) => void;
  notify: (message: string) => void;
  onDirtyChange?: (dirty: boolean) => void;
}) {
  // What a tab edits is the provider as it stood when the tab was opened: an
  // endpoint swap changes it while the dialog stays open.
  const [item, setItem] = useState(dialog.item);
  // DSH maps its fixed model slots in place of a whitelist. A provider that is
  // not saved yet has nothing for the other tabs to edit, and an account has
  // no address of its own nor, at DSH, models.
  const direct = item && !item.kind;
  const listed: [ProviderTab, string, unknown][] = [
    ["connection", "连接", true],
    ["uses", "用途", true],
    ["whitelist", "白名单", item && clientId !== "dsh"],
    [
      "modelMap",
      "模型映射",
      direct && (clientId === "dsh" || clientId === "claude"),
    ],
    ["reliability", "可靠性", item],
    ["endpoints", "端点", direct],
  ];
  const tabs = listed
    .filter(([, , offered]) => offered)
    .map(([id, name]): Tab<ProviderTab> => [id, name]);
  const tabsId = useId();
  const [tab, setTab] = useState<ProviderTab>(
    tabs.some(([id]) => id === dialog.tab) ? dialog.tab! : "connection",
  );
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
      (!dirty.current || (await confirmAction("放弃未保存的修改？")))
    )
      close();
  };
  const panel = useRef<HTMLDivElement>(null);
  // The tab a save started from the tab bar goes on to; a form's own save
  // closes the dialog.
  const onward = useRef<ProviderTab | null>(null);
  const started = useRef(false);
  const [arrival, setArrival] = useState<ProviderTab | null>(null);
  // An effect, so the tab opens on the provider as that save left it.
  useEffect(() => {
    if (arrival === null) return;
    setItem(runtime);
    setTab(arrival);
    setArrival(null);
  }, [arrival]);
  const pick = async (next: ProviderTab) => {
    if (next === tab || busy) return;
    // One form's tabs share its draft: there is nothing to ask.
    if (isFormTab(tab) && isFormTab(next)) {
      setTab(next);
      return;
    }
    const choice = dirty.current
      ? await confirmSave("有未保存的修改，切换前要保存吗？")
      : "discard";
    if (choice === "cancel") return;
    if (choice === "discard") {
      setItem(runtime);
      setTab(next);
      return;
    }
    onward.current = next;
    started.current = false;
    // The form's own button, so its validation and disabled state apply.
    panel.current
      ?.querySelector<HTMLButtonElement>("form button.primary")
      ?.click();
    if (!started.current) onward.current = null;
  };
  // Forms call `save` synchronously on submit and `finish` once it succeeded.
  const write = async (p: GatewayEdit, r: EditRevision) => {
    started.current = true;
    try {
      return await save(p, r);
    } catch (e) {
      onward.current = null;
      throw e;
    }
  };
  const saving =
    (message?: string) => async (p: GatewayEdit, r: EditRevision) => {
      await write(p, r);
      if (message) notify(message);
    };
  const finish = () => {
    if (onward.current === null) return close();
    setArrival(onward.current);
    onward.current = null;
  };
  return (
    <Modal
      title={item ? `编辑供应商 · ${item.name}` : "添加供应商"}
      close={() => void leave()}
      busy={busy}
      className="provider-dialog"
    >
      <Tabs
        label="供应商设置"
        className="provider-dialog-tabs"
        tabs={tabs}
        shown={tab}
        onPick={(next) => void pick(next)}
        ids={tabsId}
      />
      <div
        ref={panel}
        id={`${tabsId}-panel`}
        role="tabpanel"
        aria-labelledby={`${tabsId}-${tab}`}
      >
        {isFormTab(tab) && (
          <ProviderForm
            clientId={clientId}
            connectionMode={connectionMode}
            item={item}
            tab={tab}
            onTab={setTab}
            accounts={accounts}
            revision={revision}
            saved={setItem}
            close={finish}
            cancel={() => void leave()}
            save={write}
            onDirtyChange={mark}
            onBusyChange={setBusy}
          />
        )}
        {item &&
          runtime &&
          (tab === "whitelist" || (tab === "modelMap" && clientId === "dsh")) && (
            <ProviderSettings
              provider={item}
              runtime={runtime}
              clientId={clientId}
              revision={revision}
              disabled={disabled}
              close={finish}
              save={saving(
                clientId === "dsh" ? "模型映射已保存" : "白名单已保存",
              )}
              onDirtyChange={mark}
              onBusyChange={setBusy}
            />
          )}
        {item && tab === "modelMap" && clientId === "claude" && (
          <ClaudeModelMapping
            provider={item}
            revision={revision}
            close={finish}
            save={saving("模型映射已保存")}
            onDirtyChange={mark}
            onBusyChange={setBusy}
          />
        )}
        {item && runtime && tab === "endpoints" && (
          <ProviderEndpoints
            provider={item}
            runtime={runtime}
            clientId={clientId}
            revision={revision}
            close={finish}
            save={saving()}
            update={update}
            onDirtyChange={mark}
            onBusyChange={setBusy}
          />
        )}
      </div>
    </Modal>
  );
}
