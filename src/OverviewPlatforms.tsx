import { said, slot, tr, woven } from "./i18n";
import { useState } from "react";
import { CalendarClock, RotateCcw, Snowflake, X } from "lucide-react";
import type { ClientFreeze } from "./bridge-contracts";
import { clientName } from "./ClientSelection";
import { openMenu } from "./context-menu";
import type { Go } from "./destination";
import { gatewayActions, useGateway } from "./gateway-actions";
import GatewaySwitches from "./GatewaySwitches";
import { useInstance } from "./instance";
import { useFreeze } from "./MainFreeze";
import { MenuItem, MenuLine } from "./menu";
import { circuitTripped, providerRuntimeStatus } from "./provider-status";
import { useTransientError } from "./transient-error";
import { errorOf, type ClientId, type GatewayState, type Provider } from "./types";
import { localSecond } from "./usage-format";

/** The providers held back that a row names before it only counts them. */
const NAMED = 2;
const stages = [
  ["receiving", tr`接收中`],
  ["waiting", tr`等待发送`],
  ["headers", tr`等待响应`],
  ["streaming", tr`传输中`],
  ["finishing", tr`收尾中`],
] as const;

const standing = (state: GatewayState): string => {
  if (!state.running && state.recoveryPending) return tr`客户端配置尚未恢复`;
  if (state.running || state.piOnly) {
    const requests = state.pendingRequests.length;
    return [
      state.running ? tr`运行中` : tr`仅为 pi 运行`,
      requests > 0 && tr`${requests} 个请求`,
    ]
      .filter(Boolean)
      .join(" · ");
  }
  // These two are read into the gateway as they are first taken over.
  return (state.clientId === "grok" && !state.grokManaged) ||
    (state.clientId === "dsh" && !state.dshProfile)
    ? tr`未接入`
    : tr`已停用`;
};

/** Whether a provider may be sent a request that nothing takes over. */
const ordinary = (p: Provider) => p.queued && !p.specialOnly;

/**
 * Where a platform's requests go: the provider chosen, to be changed in place,
 * or in auto mode the one last used, which nobody chose.
 */
function Exit({
  state,
  name,
  disabled,
  choose,
  go,
}: {
  state: GatewayState;
  name: string;
  disabled: boolean;
  choose: (provider: Provider) => void;
  go: Go;
}) {
  const { clientId, providers } = state;
  if (!providers.length)
    return (
      <button
        type="button"
        className="text-button platform-exit"
        disabled={disabled}
        onClick={() =>
          go({ page: "gateway", clientId, dialog: { kind: "provider" } })
        }
      >
        {tr`添加供应商`}
      </button>
    );
  if (state.mode === "manual") {
    const offered = providers.filter((p) => !p.specialOnly);
    const chosen = offered.some((p) => p.id === state.selected);
    return (
      <select
        className="platform-exit"
        aria-label={tr`${name} 供应商`}
        value={chosen ? state.selected! : ""}
        disabled={disabled || !offered.length}
        onChange={(e) => {
          const next = offered.find((p) => p.id === e.target.value);
          if (next) choose(next);
        }}
      >
        {!chosen && (
          <option value="" disabled>
            {offered.length ? tr`选择供应商` : tr`没有可选的供应商`}
          </option>
        )}
        {offered.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
      </select>
    );
  }
  const shown =
    providers.find((p) => p.id === state.lastSuccessful) ??
    providers.find(ordinary);
  return shown ? (
    <span className="platform-exit" title={shown.name}>
      {shown.name}
    </span>
  ) : (
    <button
      type="button"
      className="text-button platform-exit warning"
      onClick={() => go({ page: "gateway", clientId })}
    >
      {tr`队列为空`}
    </button>
  );
}

/** What a platform being frozen still waits for, and when it goes on by itself. */
function FreezeNote({
  state,
  name,
  time,
  setTime,
  disabled,
  attempt,
  resume,
}: {
  state: ClientFreeze;
  name: string;
  /** The time being set, by what the field holds; null while none is. */
  time: string | null;
  setTime: (time: string | null) => void;
  disabled: boolean;
  /** Resolves to whether it was done; why not is told by the row. */
  attempt: (action: () => Promise<void>) => Promise<boolean>;
  /** Has it go on by itself then, or no longer. */
  resume: (at: number | null) => Promise<void>;
}) {
  const { resumeAt } = state;
  if (time !== null)
    return (
      <form
        className="platform-note"
        data-tone="ice"
        onSubmit={(e) => {
          e.preventDefault();
          const at = new Date(time).getTime();
          void (Number.isFinite(at)
            ? resume(at)
            : attempt(() => Promise.reject({ message: tr`请选择有效的恢复时间` })));
        }}
      >
        <CalendarClock size={13} aria-hidden="true" />
        <input
          type="datetime-local"
          step="1"
          aria-label={tr`恢复时间`}
          value={time}
          required
          autoFocus
          onChange={(e) => setTime(e.target.value)}
        />
        <button className="primary compact" disabled={disabled}>
          {tr`保存`}
        </button>
        <button
          type="button"
          className="secondary compact"
          disabled={disabled}
          onClick={() => setTime(null)}
        >
          {tr`取消`}
        </button>
      </form>
    );
  if (resumeAt !== null)
    return (
      <div className="platform-note" data-tone="ice">
        <CalendarClock size={13} aria-hidden="true" />
        <span>
          {woven(
            tr`${slot(0)} 自动恢复`,
            <time dateTime={new Date(resumeAt).toISOString()}>
              {localSecond(resumeAt).replace("T", " ")}
            </time>,
          )}
        </span>
        <button
          type="button"
          className="icon-button"
          aria-label={tr`取消 ${name} 定时恢复`}
          title={tr`取消定时恢复`}
          disabled={disabled}
          onClick={() => void resume(null)}
        >
          <X size={13} />
        </button>
      </div>
    );
  const counts = stages
    .filter(([key]) => state[key] > 0)
    .map(([key, label]) => `${label} ${state[key]}`);
  return counts.length ? (
    <div className="platform-note" data-tone="yellow">
      <Snowflake size={13} aria-hidden="true" />
      <span>{counts.join(" · ")}</span>
    </div>
  ) : null;
}

/**
 * A platform at a glance: whether its gateway runs and for whom, where its
 * requests go, what holds them up, and what can be done about it from here.
 */
export default function Platform({
  clientId,
  visibleClients,
  offline,
  notify,
  go,
}: {
  clientId: ClientId;
  visibleClients: readonly ClientId[];
  /** The instance does not answer: what was known of it stays, untouched. */
  offline: boolean;
  notify: (message: string) => void;
  go: Go;
}) {
  const instance = useInstance();
  const name = clientName(clientId);
  const { state, readError, refresh, update, busy, error, run, edit } =
    useGateway(clientId);
  const control = useFreeze();
  const freeze = control.state?.clients.find((c) => c.clientId === clientId);
  const [refused, setRefused] = useTransientError();
  const attempt = async (action: () => Promise<void>) => {
    setRefused("");
    try {
      await action();
      return true;
    } catch (e) {
      setRefused(errorOf(e).message);
      return false;
    }
  };
  const [time, setTime] = useState<string | null>(null);
  const resume = async (at: number | null) => {
    if (await attempt(() => control.setResume(clientId, at))) setTime(null);
  };
  const setFrozen = (frozen: boolean) =>
    void attempt(async () => {
      await control.setFrozen(frozen, clientId);
      setTime(null);
    });
  const pickTime = () =>
    setTime(localSecond(freeze?.resumeAt ?? Date.now()));
  const draining = !!freeze?.frozen && freeze.draining > 0;
  const ready = !!freeze?.frozen && !draining;
  const status = freeze?.frozen
    ? [
        ready ? tr`已冻结` : tr`等待收尾`,
        freeze.queued > 0 && tr`暂存 ${freeze.queued}`,
      ]
        .filter(Boolean)
        .join(" · ")
    : state && standing(state);
  const tone = freeze?.frozen
    ? ready
      ? "frozen"
      : "warning"
    : state && (state.running || state.piOnly)
      ? "online"
      : undefined;
  const title = (
    <button
      type="button"
      className="platform-name"
      title={tr`打开 ${name} 网关`}
      onClick={() => go({ page: "gateway", clientId })}
    >
      <span className="dot" />
      <span>
        <strong>{name}</strong>
        <small className={state && tone}>
          {state
            ? status
            : offline
              ? tr`离线`
              : readError
                ? tr`读取失败`
                : tr`正在读取…`}
        </small>
      </span>
    </button>
  );
  const places = (
    <>
      <MenuItem onPick={() => go({ page: "gateway", clientId })}>
        {tr`打开网关`}
      </MenuItem>
      <MenuItem
        onPick={() =>
          go({
            page: "usage",
            of: { clientId, providerId: null, at: Date.now() / 1000 },
          })
        }
      >
        {tr`今日用量`}
      </MenuItem>
      <MenuItem
        onPick={() =>
          go({ page: "logs", event: { id: null, clientId, providerId: null } })
        }
      >
        {tr`日志`}
      </MenuItem>
      {/* The other two have no accounts of their own to list. */}
      {clientId !== "grok" && clientId !== "dsh" && (
        <MenuItem onPick={() => go({ page: "accounts", clientId })}>
          {tr`账号`}
        </MenuItem>
      )}
    </>
  );
  if (!state)
    return (
      <section
        className="platform-row"
        data-client={clientId}
        aria-label={name}
        onContextMenu={(e) => openMenu(e, places)}
      >
        {title}
        {readError && !offline ? (
          <div className="platform-notes">
            <p className="form-error" role="alert">
              {readError}
              <button
                type="button"
                className="text-button"
                onClick={() => void refresh()}
              >
                {tr`重试`}
              </button>
            </p>
          </div>
        ) : (
          <span className="skeleton platform-waiting" aria-hidden="true" />
        )}
      </section>
    );
  const actions = gatewayActions({
    clientId,
    state,
    instance,
    visibleClients,
    run,
    edit,
    update,
    open: (dialog) => go({ page: "gateway", clientId, dialog }),
    notify,
  });
  const reset = (p: Provider) =>
    run(async () => {
      await edit({ op: "reset", id: p.id });
      notify(tr`已重置熔断`);
    });
  // Held back among those that may be sent something: the one chosen, or
  // those queued; what is only taken over counts wherever it is queued.
  const held = state.providers.filter(
    (p) =>
      circuitTripped(p) &&
      (state.mode === "manual" && !p.specialOnly
        ? p.id === state.selected
        : p.queued),
  );
  const errors = [
    ...new Set(
      [
        error,
        refused,
        offline ? "" : readError,
        said(state.error),
        said(state.configError),
        said(state.resumeError),
      ].filter(Boolean),
    ),
  ];
  const pending =
    freeze && (draining || freeze.resumeAt !== null || (ready && time !== null));
  const settling = !state.running && state.recoveryPending;
  const on = state.running || state.piOnly;
  const auto = state.mode === "auto";
  const menu = (
    <>
      {places}
      <MenuLine />
      <MenuItem
        disabled={busy || offline || !instance.takeover(clientId)}
        onPick={() =>
          settling ? actions.stop() : actions.turn(on ? "off" : "on")
        }
      >
        {settling ? tr`恢复配置` : on ? tr`停用网关` : tr`启用网关`}
      </MenuItem>
      <MenuItem
        disabled={busy || offline}
        onPick={() => actions.mode(auto ? "manual" : "auto")}
      >
        {auto ? tr`改为手动` : tr`改为自动`}
      </MenuItem>
      <MenuLine />
      <MenuItem
        disabled={!freeze || control.busy || draining || offline}
        onPick={() => setFrozen(!freeze!.frozen)}
      >
        {freeze?.frozen ? tr`解冻` : tr`冻结`}
      </MenuItem>
      {ready && (
        <>
          {(
            [
              [30, tr`30 分钟后恢复`],
              [60, tr`1 小时后恢复`],
            ] as const
          ).map(([minutes, text]) => (
            <MenuItem
              key={minutes}
              disabled={control.busy || offline}
              onPick={() => void resume(Date.now() + minutes * 60_000)}
            >
              {text}
            </MenuItem>
          ))}
          <MenuItem disabled={control.busy || offline} onPick={pickTime}>
            {freeze.resumeAt === null ? tr`定时恢复…` : tr`修改恢复时间…`}
          </MenuItem>
        </>
      )}
    </>
  );
  return (
    <section
      className="platform-row"
      data-client={clientId}
      aria-label={name}
      onContextMenu={(e) => openMenu(e, menu)}
    >
      {title}
      <GatewaySwitches
        state={state}
        actions={actions}
        name={name}
        busy={busy || offline}
        takeover={instance.takeover(clientId)}
      />
      <Exit
        state={state}
        name={name}
        disabled={busy || offline}
        choose={actions.choose}
        go={go}
      />
      <span className="platform-freeze">
        {ready && (
          <button
            type="button"
            className="icon-button"
            aria-label={freeze.resumeAt === null ? tr`定时恢复` : tr`修改时间`}
            title={freeze.resumeAt === null ? tr`定时恢复` : tr`修改恢复时间`}
            disabled={control.busy || offline}
            onClick={pickTime}
          >
            <CalendarClock size={15} />
          </button>
        )}
        <button
          type="button"
          className="secondary compact"
          disabled={!freeze || control.busy || draining || offline}
          title={
            draining
              ? tr`进行中的请求收尾后才能解冻`
              : freeze?.frozen
                ? tr`恢复 ${name} 的请求`
                : tr`暂存 ${name} 的新请求，等进行中的请求收尾`
          }
          onClick={() => setFrozen(!freeze!.frozen)}
        >
          {freeze?.frozen ? tr`解冻` : tr`冻结`}
        </button>
      </span>
      {(pending || held.length > 0 || errors.length > 0) && (
        <div className="platform-notes">
          {errors.map((text) => (
            <p key={text} className="form-error" role="alert">
              {text}
            </p>
          ))}
          {pending && (
            <FreezeNote
              state={freeze}
              name={name}
              time={ready ? time : null}
              setTime={setTime}
              disabled={control.busy || offline}
              attempt={attempt}
              resume={resume}
            />
          )}
          {held.slice(0, NAMED).map((p) => (
            <div key={p.id} className="platform-note" data-tone="yellow">
              <span className="platform-held" title={p.name}>
                {p.name}
              </span>
              <span>{providerRuntimeStatus(p, state)}</span>
              <button
                type="button"
                className="text-button"
                aria-label={tr`重置 ${p.name}`}
                disabled={busy || offline}
                onClick={() => reset(p)}
              >
                <RotateCcw size={13} />
                {tr`重置`}
              </button>
            </div>
          ))}
          {held.length > NAMED && (
            <div className="platform-note">
              <span>{tr`另有 ${held.length - NAMED} 家暂不可用`}</span>
              <button
                type="button"
                className="text-button"
                onClick={() => go({ page: "gateway", clientId })}
              >
                {tr`查看`}
              </button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
