import { tr } from "./i18n";
import { clockTime } from "./short-time";
import { useState } from "react";
import { ArrowUpDown, Plus, RefreshCw, Trash2 } from "lucide-react";
import { command } from "./bridge";
import EditBar from "./EditBar";
import type { EditRevision, SaveProvider } from "./gateway-edit";
import {
  errorOf,
  type ClientId,
  type GatewayState,
  type Provider,
} from "./types";
import { useEdit } from "./use-edit";

const same = (a: string[], b: string[]) =>
  JSON.stringify(a) === JSON.stringify(b);
/** Whether an address can be asked at: no credential, query or fragment. */
const askable = (value: string) => {
  try {
    const url = new URL(value);
    return (
      /^https?:$/.test(url.protocol) &&
      !(url.username || url.password || url.search || url.hash) &&
      !/[\x00-\x1f\x7f]/.test(value) &&
      value.length <= 2048
    );
  } catch {
    return false;
  }
};

/** The addresses a provider is reached at, how fast each answers, and which is asked first. */
export default function ProviderEndpoints({
  provider,
  clientId,
  revision,
  disabled,
  save,
  update,
}: {
  provider: Provider;
  clientId: ClientId;
  revision: string;
  disabled?: boolean;
  save: SaveProvider;
  update: (state: GatewayState) => void;
}) {
  const edit = useEdit({
    saved: provider.extraBaseUrls,
    revision,
    same,
    problem: (urls) =>
      urls.every((url) => askable(url.trim()))
        ? ""
        : tr`请输入有效的 HTTP 或 HTTPS base_url，不含凭据、查询或片段`,
    save: ({ value, revision }) =>
      save(
        {
          op: "endpointsProvider",
          id: provider.id,
          baseUrls: value.map((url) => url.trim()),
        },
        revision,
        tr`端点已保存`,
      ),
  });
  const { value: urls, dirty } = edit;
  const [probing, setProbing] = useState(false);
  const [error, setError] = useState("");
  const [swapping, setSwapping] = useState(false);
  // A swap that failed can be asked for again for as long as that is told.
  const [failed, setFailed] = useState<{
    url: string;
    message: string;
  } | null>(null);
  const change: typeof edit.change = (patch) => {
    setError("");
    setFailed(null);
    edit.change(patch);
  };
  const busy = edit.busy || swapping;
  const swap = async (baseUrl: string, revision: EditRevision) => {
    setSwapping(true);
    setFailed(null);
    try {
      await save(
        { op: "swapEndpoint", id: provider.id, baseUrl },
        revision,
        tr`主副端点已互换`,
      );
    } catch (e) {
      setFailed({ url: baseUrl, message: errorOf(e).message });
    } finally {
      setSwapping(false);
    }
  };
  const measure = async () => {
    setProbing(true);
    setError("");
    try {
      const state = await command("probe_provider_endpoints", {
        clientId,
        providerId: provider.id,
      });
      update(state);
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setProbing(false);
    }
  };
  const result = (url: string) => {
    const row = provider.endpointMeasurements.find(
      (v) => v.baseUrl.replace(/\/$/, "") === url.replace(/\/$/, ""),
    );
    if (!row) return <span className="endpoint-result">—</span>;
    const errors: Record<string, string> = {
      PROBE_TIMEOUT: tr`测速超时`,
      CONNECT_TIMEOUT: tr`连接超时`,
      TLS_HANDSHAKE_FAILED: tr`TLS 失败`,
      GATEWAY_LOOP: tr`网关回环`,
      CONNECTION_FAILED: tr`连接失败`,
    };
    return (
      <span
        className="endpoint-result"
        title={`${row.status ? `HTTP ${row.status}` : (row.error ?? "")} · ${clockTime(row.checkedAt)}`}
      >
        {row.latencyMs === null
          ? (errors[row.error ?? ""] ?? tr`测速失败`)
          : `${row.latencyMs} ms`}
        {row.status !== null && <span>HTTP {row.status}</span>}
      </span>
    );
  };
  return (
    <form
      className="gateway-form"
      onSubmit={(e) => {
        e.preventDefault();
        void edit.submit();
      }}
    >
      <div className="endpoint-toolbar">
        <strong>{tr`主 base_url`}</strong>
        <button
          type="button"
          className="text-button"
          disabled={probing || busy || dirty}
          onClick={() => void measure()}
        >
          <RefreshCw size={14} className={probing ? "spin" : ""} />
          {probing ? tr`测速中` : tr`测速`}
        </button>
      </div>
      <div className="endpoint-primary">
        <span title={provider.baseUrl}>{provider.baseUrl}</span>
        {result(provider.baseUrl)}
      </div>
      <div className="endpoint-toolbar">
        <strong>{tr`辅助 base_url`}</strong>
        <button
          type="button"
          className="text-button"
          disabled={busy || urls.length >= 8}
          onClick={() => change((urls) => [...urls, ""])}
        >
          <Plus size={14} />
          {tr`添加`}
        </button>
      </div>
      <div className="endpoint-list">
        {urls.map((url, index) => (
          <div className="endpoint-row" key={index}>
            <input
              type="url"
              required
              aria-label={tr`辅助 base_url ${index + 1}`}
              placeholder="https://api.example.invalid/v1"
              value={url}
              disabled={busy}
              onChange={(e) =>
                change((urls) =>
                  urls.map((v, i) => (i === index ? e.target.value : v)),
                )
              }
            />
            <div className="endpoint-row-actions">
              {result(url)}
              <button
                type="button"
                className="icon-button compact"
                aria-label={tr`辅助端点 ${index + 1} 设为主端点`}
                title={tr`与主端点互换`}
                disabled={busy || dirty}
                onClick={() => void swap(url, revision)}
              >
                <ArrowUpDown size={15} />
              </button>
              <button
                type="button"
                className="icon-button compact"
                aria-label={tr`删除辅助端点 ${index + 1}`}
                title={tr`删除`}
                disabled={busy}
                onClick={() =>
                  change((urls) => urls.filter((_, i) => i !== index))
                }
              >
                <Trash2 size={15} />
              </button>
            </div>
          </div>
        ))}
      </div>
      {provider.endpointMeasurements.length ? (
        <div className="endpoint-preferred">
          <span>{tr`新连接优选`}</span>
          <span title={provider.preferredBaseUrl}>
            {provider.preferredBaseUrl}
          </span>
        </div>
      ) : null}
      {error && (
        <div className="form-error" role="alert">
          {error}
        </div>
      )}
      {failed && (
        <div className="form-error" role="alert">
          {failed.message}
          <button
            type="button"
            className="text-button"
            disabled={busy || dirty}
            onClick={() => void swap(failed.url, null)}
          >
            {tr`重试`}
          </button>
        </div>
      )}
      <EditBar edit={edit} disabled={disabled || swapping} />
    </form>
  );
}
