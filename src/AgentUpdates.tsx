import { clauses, said, tr } from "./i18n";
import { useEffect, useRef } from "react";
import { Check, Copy, RefreshCw } from "lucide-react";
import {
  checkAgents,
  placeOf,
  updateAgents,
  useAgentUpdates,
} from "./agent-updates";
import { clientName } from "./ClientSelection";
import { useCopied } from "./copy";
import { enabledClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import { useTransientError } from "./transient-error";
import {
  errorOf,
  type AgentSource,
  type AgentUpdateResult,
  type AgentVersion,
} from "./types";

const statusLabel: Record<AgentVersion["status"], string> = {
  upToDate: tr`已是最新`,
  available: tr`可更新`,
  missing: tr`未安装`,
  unknown: tr`无法获取`,
  unchecked: tr`未检测`,
};
const sourceLabels: Record<AgentSource, string> = {
  npm: "npm",
  pnpm: "pnpm",
  yarn: "Yarn",
  bun: "Bun",
  volta: "Volta",
  mise: "mise",
  homebrew: "Homebrew",
  macports: "MacPorts",
  scoop: "Scoop",
  chocolatey: "Chocolatey",
  winget: "WinGet",
  apt: "APT",
  dnf: "DNF",
  apk: "APK",
  pacman: "Pacman",
  rpm: "RPM",
  snap: "Snap",
  nix: "Nix",
  deno: "Deno",
  official: tr`官方安装`,
  app: tr`随 App 安装`,
  unknown: tr`来源未知`,
};

/** The source named, or unknown where an instance of another version names one this does not know. */
const sourceLabel = (source: string) =>
  Object.hasOwn(sourceLabels, source)
    ? sourceLabels[source as AgentSource]
    : sourceLabels.unknown;

function resultLabel(result: AgentUpdateResult): string {
  switch (result.status) {
    case "updated":
      return tr`已更新到 v${result.after}`;
    case "unchanged":
      return tr`更新命令已完成但版本未变`;
    case "downgraded":
      return tr`更新后版本降低（v${result.before} → v${result.after}）`;
    case "unverified":
      return result.error
        ? tr`更新命令已完成，但无法核对版本：${said(result.error)}`
        : tr`更新命令已完成，但无法核对版本`;
    case "timedOut":
      return tr`更新超时，已停止`;
    case "failed":
      return result.code === null
        ? tr`更新失败`
        : tr`更新失败（退出码 ${result.code}）`;
  }
}

/** The installed version, and the one to update to where there is one. */
function versions(row: AgentVersion | undefined): string {
  if (!row) return "—";
  if (row.status === "available") return `v${row.installed} → v${row.latest}`;
  if (row.installed) return `v${row.installed}`;
  if (row.latest && row.status !== "missing") return tr`最新 v${row.latest}`;
  return "—";
}

const ready = (row: AgentVersion) =>
  row.status === "available" && row.updatable;

/**
 * The CLIs of the platforms the instance shown has on: their versions, the
 * latest ones, and their own updates. With `auto` they are checked as this
 * comes to be shown; an update goes on when it is not any more. Each platform
 * has its row from the start, so that what a check finds moves nothing.
 */
export default function AgentUpdates({ auto }: { auto: boolean }) {
  const { state, remote } = useInstance();
  const place = placeOf(state);
  const { rows, checking, updating, results, failures, error } =
    useAgentUpdates(place);
  const [problem, setProblem] = useTransientError();
  const { copied, copy } = useCopied();
  const failed = (e: unknown) => setProblem(errorOf(e).message);
  const prefs = useQuickPreferences(failed);
  // None until the preferences say which: all of them would be wrong.
  const enabled = prefs ? enabledClients(prefs, state.active) : null;
  const offline = state.connection.status === "offline";
  const busy = checking || updating !== null || offline;
  // What was last checked by itself. Those turned on while something is under
  // way are checked after it, and all of them once a lost server is back.
  const checked = useRef("");
  const wanted = auto && enabled ? `${place} ${enabled}` : "";
  useEffect(() => {
    if (offline) checked.current = "";
    if (busy || checked.current === wanted) return;
    checked.current = wanted;
    if (wanted) void checkAgents(place, enabled!);
  }, [busy, wanted]);
  const machine = remote
    ? state.machines.find((m) => m.id === state.active)?.name
    : null;
  const listed = enabled?.map((client) => ({
    client,
    row: rows?.find((row) => row.client === client),
  }));
  const updatable = (rows ?? [])
    .filter((row) => ready(row) && enabled?.includes(row.client))
    .map((row) => row.client);
  return (
    <>
      <div className="group-row">
        <span className="row-copy">
          {machine ? tr`平台 CLI（${machine}）` : tr`平台 CLI`}
        </span>
        {updatable.length > 1 && (
          <button
            type="button"
            className="primary"
            disabled={busy}
            onClick={() => void updateAgents(place, updatable)}
          >
            {tr`全部更新`}
          </button>
        )}
        <button
          type="button"
          className="secondary"
          aria-label={tr`检查平台 CLI 更新`}
          disabled={busy || !enabled}
          onClick={() => void checkAgents(place, enabled!, true)}
        >
          <RefreshCw size={14} className={checking ? "spin" : undefined} />
          {tr`检查更新`}
        </button>
      </div>
      {(listed || error || problem) && (
        <section className="agent-updates" aria-label={tr`平台 CLI`}>
          {enabled?.length === 0 && (
            <p className="agent-updates-empty">{tr`没有启用的平台`}</p>
          )}
          {listed?.map(({ client, row }) => {
            const result = results[client];
            const failure = failures[client];
            const name = clientName(client);
            return (
              <div
                key={client}
                className="agent-update-row"
                role="group"
                aria-label={name}
              >
                <span className="agent-update-name">{name}</span>
                <span
                  className="agent-update-versions"
                  title={
                    row &&
                    [
                      statusLabel[row.status],
                      row.source &&
                        row.status !== "missing" &&
                        sourceLabel(row.source),
                    ]
                      .filter(Boolean)
                      .join(" · ")
                  }
                >
                  {versions(row)}
                </span>
                {/* Where there is nothing to do, its version says enough. */}
                {row && !["available", "upToDate"].includes(row.status) && (
                  <span className={`agent-update-status ${row.status}`}>
                    {statusLabel[row.status]}
                  </span>
                )}
                <span className="agent-update-action">
                  {row && ready(row) && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy}
                      aria-label={tr`更新 ${name}`}
                      onClick={() => void updateAgents(place, [client])}
                    >
                      {updating === client ? tr`更新中…` : tr`更新`}
                    </button>
                  )}
                  {row?.command && row.status === "available" && (
                    <button
                      type="button"
                      className="agent-update-command"
                      title={tr`复制命令`}
                      aria-label={tr`复制命令 ${row.command}`}
                      onClick={() => void copy(row.command!).catch(failed)}
                    >
                      <code>{row.command}</code>
                      {copied === row.command ? (
                        <Check size={13} />
                      ) : (
                        <Copy size={13} />
                      )}
                    </button>
                  )}
                </span>
                {(row?.note || row?.error) && (
                  <span className="agent-update-note">
                    {clauses([said(row.note), said(row.error)])}
                  </span>
                )}
                {result && (
                  <span
                    className={`agent-update-result ${result.status}`}
                    role="status"
                  >
                    {resultLabel(result)}
                  </span>
                )}
                {result?.output && (
                  <pre className="agent-update-output">
                    {/* Where nothing ran, it says so itself. */}
                    {result.code === null ? said(result.output) : result.output}
                  </pre>
                )}
                {failure && (
                  <span className="agent-update-result failed" role="alert">
                    {failure}
                  </span>
                )}
              </div>
            );
          })}
          {offline ? (
            <p className="agent-updates-empty">{tr`「${machine}」已离线`}</p>
          ) : (
            (problem || error) && (
              <p className="form-error" role="alert">
                {problem || error}
              </p>
            )
          )}
        </section>
      )}
    </>
  );
}
