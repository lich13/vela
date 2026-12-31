import { lazy, Suspense } from "react";
import type { SaveProvider } from "./gateway-edit";
import type { GatewayDialog } from "./gateway-actions";
import { DEEPSEEK_CLIENTS } from "./GatewayControls";
import GatewayProviderDialog from "./GatewayProviderDialog";
import type { ClientId, GatewayState, Provider } from "./types";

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
    };

/** The dialog that is open over the gateway page, if one is. */
export default function GatewayDialogs({
  dialog,
  clientId,
  state,
  visibleClients,
  close,
  added,
  save,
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
  update: (state: GatewayState) => void;
  refresh: () => Promise<void>;
  notify: (text: string) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  if (!dialog) return null;
  const shown = () => {
    switch (dialog.kind) {
      case "provider":
        return (
          <GatewayProviderDialog
            clientId={clientId}
            connectionMode={state.connectionMode}
            revision={state.revision}
            platforms={visibleClients}
            close={close}
            added={added}
            save={save}
            notify={notify}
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
