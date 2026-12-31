import type { Page } from "./App";
import type { NoticeTarget, ProviderAction } from "./bridge-contracts";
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
  /** The list of the instances, over the page shown. */
  | { page: "instances" }
  | {
      page: "gateway";
      clientId: ClientId;
      /** Opened once the platform's gateway is read. */
      dialog?: GatewayDialog;
      /** A provider of the platform, and which of its dialogs. */
      provider?: { id: string; action?: ProviderAction };
    }
  /** The accounts of a platform. */
  | { page: "accounts"; clientId: ClientId }
  | {
      page: "usage";
      /**
       * With `at`, in seconds, the usage of that day. Without a platform, what
       * all of them used today, or the models of it that have no price.
       */
      of: {
        clientId: ClientId | null;
        providerId: string | null;
        at?: number;
        unpriced?: boolean;
      };
    }
  | {
      page: "logs";
      /**
       * Without an `id`, what the log holds of the platform or its provider,
       * or all of it; with `at`, in milliseconds, of the minutes around that
       * time.
       */
      event: {
        id: string | null;
        clientId: ClientId | null;
        providerId: string | null;
        /** Of these alone: why they went wrong. */
        reason?: string;
        at?: number;
      };
    };
export type Go = (to: Destination) => void;

/** The log and all of it, whatever it was narrowed to before. */
export const wholeLog: Destination = {
  page: "logs",
  event: { id: null, clientId: null, providerId: null },
};

/** Where what a notice is of is shown. */
export function noticeDestination({
  page,
  clientId,
  providerId,
  action,
}: NoticeTarget): Destination {
  if (page === "logs")
    return { page, event: { id: null, clientId, providerId } };
  if (page === "instances") return { page };
  if (!clientId || page === "overview") return { page };
  if (page === "accounts") return { page, clientId };
  return {
    page,
    clientId,
    provider: providerId === null ? undefined : { id: providerId, action },
  };
}
