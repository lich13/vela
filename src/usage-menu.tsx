import { tr } from "./i18n";
import { copyText } from "./copy";
import type { Go } from "./destination";
import { MenuItem, MenuLine } from "./menu";
import type { ClientId } from "./types";
import { modelName, modelOf, priceableModel } from "./usage-log-columns";
import { TOOL_OPERATIONS } from "./usage-operations";
import {
  gatewayClient,
  type Totals,
  type TrendSplit,
  type UsageRecord,
} from "./usage-types";
import type { UsageView } from "./usage-view";

/** What the page has to send the window on with. */
export type Leads = {
  go?: Go;
  /** The platform whose gateway has a provider, the client's own first. */
  gatewayOf: (provider: string | null, client?: string) => ClientId | undefined;
  /** Opens the price of a model that has none. */
  price: (model: string) => void;
};
/** Where a request leads: each null where there is no such place. */
export type Places = Record<"logs" | "provider" | "price", (() => void) | null>;

const providerPlace = (
  { go, gatewayOf }: Leads,
  id: string | null,
  client?: string,
) => {
  const clientId = gatewayOf(id, client);
  return go && id && clientId
    ? () => go({ page: "gateway", clientId, provider: { id } })
    : null;
};

export function placesOf(r: UsageRecord, leads: Leads): Places {
  const { go, price } = leads;
  const providerId = r.attempts.at(-1)?.provider ?? null;
  const model = r.attempts.map(priceableModel).find(Boolean);
  return {
    // The log is the gateways': it knows nothing of a session's requests.
    logs:
      go && r.source === "proxy"
        ? () =>
            go({
              page: "logs",
              event: {
                id: null,
                clientId: gatewayClient(r.client),
                providerId,
                at: r.finishedAt ?? r.startedAt,
              },
            })
        : null,
    provider: providerPlace(leads, providerId, r.client),
    price: model ? () => price(model) : null,
  };
}

const onward = ({ logs, provider, price }: Places) => (
  <>
    {logs && <MenuItem onPick={logs}>{tr`对应日志`}</MenuItem>}
    {provider && <MenuItem onPick={provider}>{tr`打开供应商`}</MenuItem>}
    {price && <MenuItem onPick={price}>{tr`给此模型定价…`}</MenuItem>}
  </>
);
const only: Record<TrendSplit, string> = {
  provider: tr`只看此供应商`,
  model: tr`只看此模型`,
  entryKey: tr`只看此 Key`,
  client: tr`只看此平台`,
};
type Narrow = (next: Partial<UsageView>) => void;
const narrowed = (split: TrendSplit, id: string): Partial<UsageView> => ({
  [split]: id,
  ...(split === "provider" && { curvePick: "" }),
});

/** What is offered of a request in the list. */
export function requestItems({
  record: r,
  places,
  open,
  narrow,
  failed,
}: {
  record: UsageRecord;
  places: Places;
  open: () => void;
  narrow: Narrow;
  failed: (error: unknown) => void;
}) {
  const a = r.attempts.at(-1)!;
  const filters: [TrendSplit, string | null | undefined][] = [
    ["provider", a.provider],
    ["model", modelOf(a)],
    ["entryKey", r.entryKey],
  ];
  const copy = (text: string) => void copyText(text).catch(failed);
  const model = modelName(a);
  return (
    <>
      <MenuItem onPick={open}>{tr`查看详情`}</MenuItem>
      {filters.map(
        ([split, id]) =>
          id && (
            <MenuItem key={split} onPick={() => narrow(narrowed(split, id))}>
              {only[split]}
            </MenuItem>
          ),
      )}
      {onward(places)}
      <MenuLine />
      {model && (
        <MenuItem onPick={() => copy(model)}>{tr`复制模型名`}</MenuItem>
      )}
      <MenuItem onPick={() => copy(r.id)}>{tr`复制请求 ID`}</MenuItem>
      {a.errorCode && (
        <MenuItem onPick={() => copy(a.errorCode!)}>{tr`复制错误`}</MenuItem>
      )}
    </>
  );
}

/** What is offered of what the page's figures or its curves are split by. */
export function groupItems({
  split,
  id,
  totals,
  client,
  leads,
  open,
  narrow,
  failed,
}: {
  split: TrendSplit;
  id: string;
  totals?: Totals;
  /** The platform the page is narrowed to, if it is. */
  client: string;
  leads: Leads;
  /** Lists its requests. */
  open: () => void;
  narrow: Narrow;
  failed: (error: unknown) => void;
}) {
  const { go, gatewayOf, price } = leads;
  const named = split === "model" && !TOOL_OPERATIONS.has(id);
  const providerId = split === "provider" ? id : null;
  const clientId = gatewayOf(providerId, client);
  return (
    <>
      <MenuItem onPick={open}>{tr`查看请求`}</MenuItem>
      <MenuItem onPick={() => narrow(narrowed(split, id))}>
        {only[split]}
      </MenuItem>
      {onward({
        logs:
          go && clientId
            ? () =>
                go({ page: "logs", event: { id: null, clientId, providerId } })
            : null,
        provider: providerPlace(leads, providerId, client),
        price: named && totals?.unpriced ? () => price(id) : null,
      })}
      <MenuLine />
      {named && (
        <MenuItem onPick={() => void copyText(id).catch(failed)}>
          {tr`复制模型名`}
        </MenuItem>
      )}
    </>
  );
}
