import { tr } from "./i18n";
import {
  ArrowDown,
  ArrowRightLeft,
  ArrowUp,
  ArrowUpToLine,
  ChartNoAxesCombined,
  CircleDot,
  CopyPlus,
  Gauge,
  Link2,
  ListChecks,
  ListMinus,
  ListPlus,
  Pencil,
  RefreshCw,
  RotateCcw,
  ScrollText,
  SquarePen,
  Trash2,
  Waypoints,
  type LucideIcon,
} from "lucide-react";
import type { ProviderAct } from "./GatewayProviderPane";
import { MenuItem, MenuLine } from "./menu";
import { circuitTripped } from "./provider-status";
import type { ClientId, GatewayState, Provider } from "./types";

/** Another instance something can be copied to. */
export type Place = { id: string; name: string };

/**
 * Everything that is done with a provider, the same under the pointer on its
 * row or on the head of its pane as in that pane's “⋯”.
 */
export default function ProviderMenu({
  clientId,
  provider: p,
  mode,
  chosen,
  first,
  last,
  elsewhere,
  disabled,
  rename,
  act,
}: {
  clientId: ClientId;
  provider: Provider;
  mode: GatewayState["mode"];
  /** The one manual mode sends to. */
  chosen: boolean;
  /** Where it stands in the list. */
  first: boolean;
  last: boolean;
  elsewhere: readonly Place[];
  disabled: boolean;
  /** Where its name is edited: in the list, or in the head of its pane. */
  rename: "rename" | "retitle";
  act: (action: ProviderAct, id: string) => void;
}) {
  const auto = mode === "auto";
  const item = (
    icon: LucideIcon,
    text: string,
    action: ProviderAct,
    off = false,
  ) => (
    <MenuItem
      icon={icon}
      disabled={disabled || off}
      onPick={() => act(action, p.id)}
    >
      {text}
    </MenuItem>
  );
  return (
    <>
      {!auto &&
        !p.specialOnly &&
        !chosen &&
        item(CircleDot, tr`选择`, "choose")}
      {p.queued
        ? item(ListMinus, tr`移出自动队列`, "dequeue")
        : item(ListPlus, tr`加入自动队列`, "enqueue")}
      {auto &&
        !p.specialOnly &&
        item(CircleDot, tr`只用这家（切到手动）`, "choose")}
      <MenuLine />
      {!(first && last) && (
        <>
          {item(ArrowUpToLine, tr`移到最前`, "first", first)}
          {item(ArrowUp, tr`上移`, "up", first)}
          {item(ArrowDown, tr`下移`, "down", last)}
        </>
      )}
      <MenuLine />
      {item(Waypoints, tr`测试`, "testing")}
      {circuitTripped(p) && item(RotateCcw, tr`重置熔断`, "reset")}
      <MenuLine />
      {item(Pencil, tr`重命名`, rename)}
      {item(SquarePen, tr`编辑连接`, "connection")}
      {item(Gauge, tr`并发与 RPM`, "caps")}
      {clientId !== "dsh" && item(ListChecks, tr`白名单`, "whitelist")}
      {(clientId === "dsh" || clientId === "claude") &&
        item(ArrowRightLeft, tr`模型映射`, "modelMap")}
      {item(Link2, tr`复制地址`, "copyAddress")}
      <MenuLine />
      {item(
        CopyPlus,
        elsewhere.length ? tr`创建副本到此实例` : tr`创建副本`,
        "duplicate",
      )}
      {elsewhere.map((place) => (
        <MenuItem
          key={place.id}
          icon={CopyPlus}
          disabled={disabled}
          title={tr`连同 Token 和设置复制到该实例`}
          onPick={() => act({ copyTo: place }, p.id)}
        >
          {tr`创建副本到「${place.name}」`}
        </MenuItem>
      ))}
      <MenuLine />
      {!p.quotaOff && item(RefreshCw, tr`刷新额度`, "refreshQuota")}
      {item(ChartNoAxesCombined, tr`查看用量`, "usage")}
      {item(ScrollText, tr`查看日志`, "logs")}
      <MenuLine />
      <MenuItem
        icon={Trash2}
        danger
        disabled={disabled}
        onPick={() => act("delete", p.id)}
      >
        {tr`删除`}
      </MenuItem>
    </>
  );
}
