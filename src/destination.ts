import type { Page } from "./App";
import type { ProviderAction } from "./bridge-contracts";
import type { GatewayDialog } from "./gateway-actions";
import type { ClientId } from "./types";

/** What can be shown by its name alone. */
export type Named = Page | "settings";
/**
 * Where the window is sent: a page, a platform's gateway with what is to be
 * done there, the usage of a platform or of one of its providers, or an event
 * of the log. The settings lie over the page shown.
 */
export type Destination =
  | { page: Named }
  | {
      page: "gateway";
      clientId: ClientId;
      /** Opened once the platform's gateway is read. */
      dialog?: GatewayDialog;
      /** A provider of the platform, and which of its dialogs. */
      provider?: { id: string; action?: ProviderAction };
    }
  | {
      page: "usage";
      /**
       * With `at`, in seconds, the usage of that day. Without a platform, what
       * all of them used today.
       */
      of: { clientId: ClientId | null; providerId: string | null; at?: number };
    }
  | {
      page: "logs";
      event: { id: string; clientId: ClientId; providerId: string | null };
    };
export type Go = (to: Destination) => void;
