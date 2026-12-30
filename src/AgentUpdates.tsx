import { clauses, said, tr } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { Check, Copy, PackageCheck } from "lucide-react";
import { command } from "./bridge";
import { clientName } from "./ClientSelection";
import { enabledClients, useQuickPreferences } from "./enabled-clients";
import { useInstance } from "./instance";
import { useTransientError } from "./transient-error";
import {
  errorOf,
  type AgentSource,
  type AgentUpdateResult,
  type AgentVersion,
  type ClientId,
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
function versions(row: AgentVersion): string {
  if (row.status === "available") return `v${row.installed} → v${row.latest}`;
  if (row.installed) return `v${row.installed}`;
  if (row.latest && row.status !== "missing") return tr`最新 v${row.latest}`;
  return "—";
}

const ready = (row: AgentVersion) =>
  row.status === "available" && row.updatable;

/** `record` without `client`'s entry. */
function without<T>(
  record: Partial<Record<ClientId, T>>,
  client: ClientId,
): Partial<Record<ClientId, T>> {
  const { [client]: _, ...rest } = record;
  return rest;
}

/**
 * The CLIs of the platforms the instance shown has on: their versions, the
 * latest ones, and their own updates. Everything belongs to that instance and
 * those platforms: a switch, a reconnect or a platform turned on or off
 * clears it, and an update not yet sent is not sent.
 */
export default function AgentUpdates() {
  const { state, remote, key } = useInstance();
  const [rows, setRows] = useState<AgentVersion[] | null>(null),
    [checking, setChecking] = useState(false),
    [updating, setUpdating] = useState<ClientId | null>(null),
    [results, setResults] = useState<Partial<Record<ClientId, AgentUpdateResult>>>({}),
    [failures, setFailures] = useState<Partial<Record<ClientId, string>>>({}),
    [copied, setCopied] = useState<string | null>(null),
    [error, setError] = useTransientError();
  const prefs = useQuickPreferences((e) => setError(errorOf(e).message));
  // None until the preferences say which: all of them would be wrong.
  const enabled = prefs ? enabledClients(prefs, state.active) : null;
  // What is under way belongs to the instance and the platforms it started on.
  const at = `${key}|${enabled?.join(",") ?? ""}`;
  const current = useRef(at);
  current.current = at;
  const on = useRef(enabled);
  on.current = enabled;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    setRows(null);
    setResults({});
    setFailures({});
    setUpdating(null);
    setChecking(false);
  }, [at]);
  const live = (started: string) =>
    mounted.current && current.current === started;
  const check = () => {
    if (!enabled) return;
    const started = at;
    setChecking(true);
    setError("");
    setResults({});
    setFailures({});
    void command("check_agent_versions", { clients: enabled })
      .then((next) => {
        if (live(started)) setRows(next);
      })
      .catch((e) => {
        if (live(started)) setError(errorOf(e).message);
      })
      .finally(() => {
        if (live(started)) setChecking(false);
      });
  };
  /**
   * Runs one update where `started` still holds and `client` is still on;
   * false once not. Its row becomes the platform as checked again after it.
   */
  const update = async (
    client: ClientId,
    started: string,
  ): Promise<boolean> => {
    if (!live(started) || !on.current?.includes(client)) return false;
    setUpdating(client);
    setResults((before) => without(before, client));
    setFailures((before) => without(before, client));
    try {
      const result = await command("update_agent", { client });
      if (!live(started)) return false;
      setResults((before) => ({ ...before, [client]: result }));
      const version = result.version;
      if (version)
        setRows(
          (before) =>
            before?.map((row) => (row.client === client ? version : row)) ??
            null,
        );
      return true;
    } catch (e) {
      if (!live(started)) return false;
      const message = errorOf(e).message;
      setFailures((before) => ({ ...before, [client]: message }));
      return true;
    } finally {
      if (live(started)) setUpdating(null);
    }
  };
  const updateAll = async () => {
    const started = at;
    for (const row of (rows ?? []).filter(ready))
      if (!(await update(row.client, started))) return;
  };
  const copy = (text: string) => {
    void navigator.clipboard
      .writeText(text)
      .then(() => {
        if (!mounted.current) return;
        setCopied(text);
        setTimeout(() => {
          if (mounted.current) setCopied((now) => (now === text ? null : now));
        }, 2000);
      })
      .catch(() => {
        if (mounted.current) setError(tr`无法写入剪贴板`);
      });
  };
  const busy = checking || updating !== null;
  const machine = remote
    ? state.machines.find((m) => m.id === state.active)?.name
    : null;
  const updatable = (rows ?? []).filter(ready);
  return (
    <>
      <div className="group-row">
        <span className="row-copy">{tr`平台 CLI`}</span>
        <button
          type="button"
          className="secondary"
          disabled={busy || !enabled}
          onClick={check}
        >
          <PackageCheck
            size={15}
            className={checking ? "spin" : undefined}
          />
          {tr`Agent 更新`}
        </button>
      </div>
      {(rows || error) && (
        <section className="agent-updates" aria-label={tr`Agent 更新`}>
          {(machine || updatable.length > 1) && (
            <div className="agent-updates-head">
              {machine && (
                <span className="agent-updates-instance">{tr`实例：${machine}`}</span>
              )}
              {updatable.length > 1 && (
                <button
                  type="button"
                  className="secondary"
                  disabled={busy}
                  onClick={() => void updateAll()}
                >
                  {tr`全部更新`}
                </button>
              )}
            </div>
          )}
          {rows && rows.length === 0 && (
            <p className="agent-updates-empty">{tr`没有启用的平台`}</p>
          )}
          {rows?.map((row) => {
            const result = results[row.client];
            const failure = failures[row.client];
            const name = clientName(row.client);
            return (
              <div
                key={row.client}
                className="agent-update-row"
                role="group"
                aria-label={name}
              >
                <span className="agent-update-name">{name}</span>
                <span className="agent-update-versions">
                  {versions(row)}
                </span>
                <span className={`agent-update-status ${row.status}`}>
                  {statusLabel[row.status]}
                </span>
                {row.source && row.status !== "missing" && (
                  <span className="agent-update-source">
                    {sourceLabel(row.source)}
                  </span>
                )}
                <span className="agent-update-action">
                  {ready(row) && (
                    <button
                      type="button"
                      className="secondary"
                      disabled={busy}
                      aria-label={tr`更新 ${name}`}
                      onClick={() => void update(row.client, at)}
                    >
                      {updating === row.client ? tr`更新中…` : tr`更新`}
                    </button>
                  )}
                  {row.command && row.status === "available" && (
                    <button
                      type="button"
                      className="agent-update-command"
                      title={tr`复制命令`}
                      aria-label={tr`复制命令 ${row.command}`}
                      onClick={() => copy(row.command!)}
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
                {(row.note || row.error) && (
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
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
        </section>
      )}
    </>
  );
}
