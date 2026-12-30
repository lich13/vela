import { tr } from "./i18n";
import { lazy, Suspense } from "react";
import { command } from "./bridge";
import type { SaveProvider } from "./gateway-edit";
import type { GatewayDialog } from "./gateway-actions";
import { DEEPSEEK_CLIENTS } from "./GatewayControls";
import GatewayProviderDialog from "./GatewayProviderDialog";
import { useInstance } from "./instance";
import Modal from "./Modal";
import type { ClientId, GatewayState, Provider } from "./types";
import { useWindowDialog } from "./window-dialogs";

const ProviderTesting = lazy(() => import("./ProviderTesting"));
const DshProfile = lazy(() => import("./DshProfile"));
const GrokImport = lazy(() => import("./GrokImport"));
const DeepSeekKey = lazy(() => import("./DeepSeekKey"));
const PiImport = lazy(() => import("./PiImport"));

/** What lies over the page: something to fill in, or done with one provider. */
export type Dialog =
  | GatewayDialog
  | {
      kind: "testing";
      item: Provider;
      /** Which request for it from outside the page; none from the page itself. */
      sequence?: number;
    }
  | {
      kind: "copy";
      item: Provider;
      /** The other instances it can go to. */
      elsewhere: { id: string; name: string }[];
    };

/** Asks where a copy of a provider goes: beside it, or to another instance. */
function CopyTarget({
  item,
  elsewhere,
  close,
  duplicate,
  copy,
}: {
  item: Provider;
  elsewhere: { id: string; name: string }[];
  close: () => void;
  duplicate: (p: Provider) => void;
  copy: (p: Provider, target: { id: string; name: string }) => void;
}) {
  useWindowDialog(close);
  const to = (go: () => void) => () => {
    close();
    go();
  };
  return (
    <Modal title={tr`创建副本`} close={close} compact>
      <p className="confirmation-message">
        {tr`把「${item.name}」连同令牌和设置复制到：`}
      </p>
      <div className="copy-targets">
        <button
          type="button"
          className="secondary"
          onClick={to(() => duplicate(item))}
        >
          {tr`此实例`}
        </button>
        {elsewhere.map((target) => (
          <button
            key={target.id}
            type="button"
            className="secondary"
            onClick={to(() => copy(item, target))}
          >
            {target.name}
          </button>
        ))}
      </div>
    </Modal>
  );
}

/** The dialog that is open over the gateway page, if one is. */
export default function GatewayDialogs({
  dialog,
  clientId,
  state,
  visibleClients,
  close,
  added,
  save,
  run,
  duplicate,
  update,
  refresh,
  notify,
  onDirtyChange,
}: {
  dialog: Dialog | null;
  clientId: ClientId;
  state: GatewayState;
  visibleClients: readonly ClientId[];
  close: () => void;
  added: (id: string | undefined) => void;
  save: SaveProvider;
  run: (fn: () => Promise<unknown>) => void;
  duplicate: (p: Provider) => void;
  update: (state: GatewayState) => void;
  refresh: () => Promise<void>;
  notify: (text: string) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { state: instance } = useInstance();
  if (!dialog) return null;
  const copy = (p: Provider, target: { id: string; name: string }) =>
    run(async () => {
      await command("copy_provider", {
        clientId,
        providerId: p.id,
        instance: instance.active,
        target: target.id,
      });
      notify(tr`已在「${target.name}」创建副本`);
    });
  const shown = () => {
    switch (dialog.kind) {
      case "provider":
        return (
          <GatewayProviderDialog
            clientId={clientId}
            connectionMode={state.connectionMode}
            accounts={state.accounts}
            revision={state.revision}
            close={close}
            added={added}
            save={save}
            onDirtyChange={onDirtyChange}
          />
        );
      case "testing":
        return (
          <ProviderTesting
            // Asked for from the quick panel while it is open, it begins anew.
            key={`${dialog.item.id}#${dialog.sequence ?? ""}`}
            onDirtyChange={onDirtyChange}
            gateway={state}
            provider={
              state.providers.find((p) => p.id === dialog.item.id) ??
              dialog.item
            }
            close={close}
          />
        );
      case "copy":
        return (
          <CopyTarget
            item={dialog.item}
            elsewhere={dialog.elsewhere}
            close={close}
            duplicate={duplicate}
            copy={copy}
          />
        );
      case "dsh":
        return (
          <DshProfile
            state={state}
            close={close}
            update={update}
            notify={notify}
          />
        );
      case "grokImport":
        return <GrokImport close={close} update={update} notify={notify} />;
      case "piImport":
        return <PiImport close={close} update={update} />;
      case "deepseek":
        return (
          <DeepSeekKey
            // Only the platforms the instance shows are offered.
            clients={DEEPSEEK_CLIENTS.filter((id) =>
              visibleClients.includes(id),
            )}
            close={close}
            notify={notify}
            refresh={() => void refresh()}
          />
        );
    }
  };
  return <Suspense fallback={null}>{shown()}</Suspense>;
}
