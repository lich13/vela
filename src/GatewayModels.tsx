import { useEffect, useState } from "react";
import { Plus, RefreshCw, Search, X } from "lucide-react";
import { command } from "./bridge";
import type {
  GatewayModels as ModelView,
  ModelSearch,
} from "./bridge-contracts";
import { errorOf, sortEfforts, type ClientId } from "./types";
import { useTransientError } from "./transient-error";
import { compact } from "./usage-types";

const price = (value: string | null | undefined) =>
  value == null ? "—" : value;
const efforts = (metadata: { reasoningEfforts: object | null } | null) =>
  sortEfforts(Object.keys(metadata?.reasoningEfforts ?? {}));
const priceSource = (source: string) =>
  ({ fixed: "固定价格", sub2api: "Wei-Shaw", models_dev: "models.dev" })[
    source
  ] ?? source;

export default function GatewayModels({ clientId }: { clientId: ClientId }) {
  const [view, setView] = useState<ModelView | null>(null);
  const [error, setError] = useTransientError();
  // Without the list the page has nothing to show, so a failed read stays.
  const [readError, setReadError] = useState("");
  const [busy, setBusy] = useState(false);
  const [search, setSearch] = useState("");
  const [manual, setManual] = useState("");
  const [hits, setHits] = useState<ModelSearch | null>(null);
  const [searching, setSearching] = useState(false);
  const [picker, setPicker] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [custom, setCustom] = useState<{
    id: string;
    context: string;
    efforts: string;
    /** pi only: the output limit, and images in or not ("" leaves it to the index). */
    output: string;
    images: "" | "yes" | "no";
  } | null>(null);
  const pi = clientId === "pi";
  useEffect(() => {
    let gone = false;
    void command("get_gateway_models", { clientId })
      .then((value) => {
        if (!gone) setView(value);
      })
      .catch((e) => {
        if (!gone) setReadError(errorOf(e).message);
      });
    return () => {
      gone = true;
    };
  }, [clientId]);
  useEffect(() => {
    let gone = false;
    setHits(null);
    if (!adding && !picker) return;
    setSearching(true);
    const timer = setTimeout(() => {
      void command("search_models_dev", { query: search, limit: 50 })
        .then((value) => {
          if (!gone) setHits(value);
        })
        .catch((e) => {
          if (!gone) setHits({ hits: [], error: errorOf(e).message });
        })
        .finally(() => {
          if (!gone) setSearching(false);
        });
    }, 250);
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, [search, adding, picker]);
  async function run(work: () => Promise<ModelView>) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      setView(await work());
    } catch (e) {
      setError(errorOf(e).message);
    } finally {
      setBusy(false);
    }
  }
  const edit = (
    op: "add" | "remove" | "pin" | "unpin" | "first",
    id: string,
    source?: string,
  ) => run(() => command("edit_model_list", { clientId, op, id, source }));
  const customEfforts = sortEfforts(
    custom?.efforts.split(/[\s,，·]+/).filter(Boolean) ?? [],
  );
  const customContext = custom?.context.trim() ? Number(custom.context) : null;
  const customOutput =
    pi && custom?.output.trim() ? Number(custom.output) : null;
  const customImages =
    pi && custom?.images ? custom.images === "yes" : null;
  const saveCustom = (
    context: number | null,
    efforts: string[] | null,
    output: number | null = null,
    images: boolean | null = null,
  ) =>
    custom &&
    run(async () => {
      const next = await command("edit_model_list", {
        clientId,
        op: "custom",
        id: custom.id,
        context,
        efforts,
        ...(pi ? { output, images } : {}),
      });
      setCustom(null);
      return next;
    });
  // Each is shown where it was asked for: under its model, or over the list.
  const parameters = custom && (
    <form
      className="model-picker"
      onSubmit={(e) => {
        e.preventDefault();
        void saveCustom(
          customContext,
          customEfforts.length ? customEfforts : null,
          customOutput,
          customImages,
        );
      }}
    >
      <div className="model-picker-heading">
        <strong>编辑参数 · {custom.id}</strong>
        <button
          type="button"
          className="icon-button"
          aria-label="关闭参数编辑"
          onClick={() => setCustom(null)}
        >
          <X size={16} />
        </button>
      </div>
      <div className="model-input-row">
        <label>
          上下文 / Token
          <input
            inputMode="numeric"
            value={custom.context}
            onChange={(e) =>
              setCustom({
                ...custom,
                context: e.target.value.replace(/\D/g, ""),
              })
            }
            maxLength={10}
            placeholder="例如 1050000"
          />
        </label>
        <label>
          推理档位
          <input
            value={custom.efforts}
            onChange={(e) =>
              setCustom({ ...custom, efforts: e.target.value })
            }
            maxLength={200}
            placeholder="空格分隔，例如 low medium high xhigh max"
          />
        </label>
        {pi && (
          <label>
            输出上限
            <input
              inputMode="numeric"
              value={custom.output}
              onChange={(e) =>
                setCustom({
                  ...custom,
                  output: e.target.value.replace(/\D/g, ""),
                })
              }
              maxLength={10}
              placeholder="例如 32000"
            />
          </label>
        )}
        {pi && (
          <label>
            图片输入
            <select
              value={custom.images}
              onChange={(e) =>
                setCustom({
                  ...custom,
                  images: e.target.value as "" | "yes" | "no",
                })
              }
            >
              <option value="">默认</option>
              <option value="yes">支持</option>
              <option value="no">不支持</option>
            </select>
          </label>
        )}
        <button
          disabled={
            busy ||
            (customContext == null &&
              !customEfforts.length &&
              customOutput == null &&
              customImages == null) ||
            customContext === 0 ||
            customOutput === 0
          }
        >
          保存
        </button>
        <button
          type="button"
          disabled={
            busy || !view?.models.find((m) => m.id === custom.id)?.custom
          }
          onClick={() => void saveCustom(null, null)}
        >
          恢复默认
        </button>
      </div>
    </form>
  );
  const searcher = (
    <div className="model-picker">
      <div className="model-picker-heading">
        <strong>{picker ? `指定来源 · ${picker}` : "添加模型"}</strong>
        <button
          className="icon-button"
          aria-label="关闭模型搜索"
          onClick={() => {
            setAdding(false);
            setPicker(null);
          }}
        >
          <X size={16} />
        </button>
      </div>
      {!picker && (
        <form
          className="model-input-row"
          onSubmit={(e) => {
            e.preventDefault();
            void edit("add", manual.trim());
          }}
        >
          <label>
            模型 ID
            <input
              value={manual}
              onChange={(e) => setManual(e.target.value)}
              maxLength={256}
              placeholder="直接输入模型 ID"
            />
          </label>
          <button disabled={busy || !manual.trim()}>添加 ID</button>
        </form>
      )}
      <label className="search">
        <Search size={16} />
        <input
          aria-label="搜索 models.dev"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="搜索模型 ID 或名称"
        />
      </label>
      {hits?.error && (
        <p role="alert" className="form-error">
          {hits.error}
        </p>
      )}
      {searching ? (
        <p role="status">搜索中…</p>
      ) : hits && !hits.error && !hits.hits.length ? (
        <p>没有匹配模型</p>
      ) : (
        <ul className="model-search-results">
          {hits?.hits.map((hit) => (
            <li key={hit.source}>
              <div>
                <strong title={hit.model}>{hit.model}</strong>
                <span title={hit.source}>
                  {hit.providerName || hit.provider} · {hit.name} ·{" "}
                  {compact(hit.context)}
                </span>
              </div>
              <button
                disabled={
                  busy ||
                  (!picker &&
                    view?.models.some(
                      (m) => m.id === hit.model && m.manual,
                    ))
                }
                onClick={() =>
                  void edit(
                    picker ? "pin" : "add",
                    picker ?? hit.model,
                    hit.source,
                  )
                }
              >
                {picker
                  ? "使用此来源"
                  : view?.models.some((m) => m.id === hit.model && m.manual)
                    ? "已添加"
                    : "添加"}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
  return (
    <section className="gateway-models" aria-label="网关模型列表">
      <div className="model-panel-heading">
        <p className="muted">
          {view
            ? `${view.models.length} 个模型 · ${view.providers.length} 家在队供应商`
            : "读取模型列表…"}
        </p>
        <div className="model-actions">
          <button
            disabled={busy || !view?.providers.length}
            onClick={() =>
              void run(() => command("refresh_gateway_models", { clientId }))
            }
          >
            <RefreshCw size={14} />
            刷新全部供应商
          </button>
          <button
            disabled={busy}
            onClick={() =>
              void run(async () => {
                await command("update_models_dev");
                return command("get_gateway_models", { clientId });
              })
            }
          >
            刷新 models.dev
          </button>
          {!view?.passthrough && (
            <button
              disabled={busy || !view}
              onClick={() => {
                setAdding(!adding);
                setCustom(null);
                setPicker(null);
                setSearch("");
              }}
            >
              <Plus size={14} />
              添加模型
            </button>
          )}
        </div>
      </div>
      {(error || readError || view?.error) && (
        <p className="banner error" role="alert">
          {error || readError || view?.error}
        </p>
      )}
      {view && (
        <>
          <p className="model-index muted">
            models.dev：{view.modelsDev.providers} 家 /{" "}
            {view.modelsDev.models.toLocaleString()} 条
            {view.modelsDev.updatedAt
              ? ` · ${new Date(view.modelsDev.updatedAt).toLocaleString()}`
              : " · 尚无索引"}
            {view.modelsDev.error && ` · ${view.modelsDev.error}`}
          </p>
          {adding && searcher}
          {view.models.length ? (
            <ul className="group model-rows">
              {view.models.map((model) => (
                <li key={model.id}>
                  <div className="model-row">
                    <div className="row-copy">
                      <strong title={model.id}>
                        {model.id}
                        {model.metadata?.name && (
                          <span className="muted">{model.metadata.name}</span>
                        )}
                      </strong>
                      <span className="muted">
                        <span title="上下文">
                          {compact(model.metadata?.context)}
                        </span>
                        <span title="推理档位">
                          {efforts(model.metadata).join(" · ") || "—"}
                        </span>
                        {model.price && (
                          <span
                            className={
                              model.price.deviation ? "warning" : undefined
                            }
                          >
                            每百万 Token：输入 ${price(model.price.inputPerM)}
                            ，输出 ${price(model.price.outputPerM)}，缓存读 $
                            {price(model.price.cacheReadPerM)}（
                            {priceSource(model.price.source)}
                            {model.price.deviation && "，偏差≥25%"}）
                          </span>
                        )}
                      </span>
                      <span className="muted">
                        {model.providers.map((p) => (
                          <span key={p.id}>{p.name}</span>
                        ))}
                        {model.manual && <span>手动</span>}
                        {model.manual && !model.providers.length && (
                          <span title="供应商尚未声明支持此模型，路由仍按原规则判断">
                            未声明支持
                          </span>
                        )}
                        {model.source && <span>{model.source}</span>}
                      </span>
                    </div>
                    <div className="model-row-actions">
                      <button
                        className="text-button"
                        disabled={busy}
                        title={
                          model.custom
                            ? "已手动设置上下文或推理档位"
                            : undefined
                        }
                        onClick={() => {
                          setCustom({
                            id: model.id,
                            context: String(model.metadata?.context ?? ""),
                            efforts: efforts(model.metadata).join(" "),
                            output: String(model.metadata?.output ?? ""),
                            images:
                              model.custom?.images == null
                                ? ""
                                : model.custom.images
                                  ? "yes"
                                  : "no",
                          });
                          setPicker(null);
                          setAdding(false);
                        }}
                      >
                        {model.custom ? "已改参数" : "编辑参数"}
                      </button>
                      {clientId === "agy" && (
                        <button
                          className="text-button"
                          disabled={busy}
                          aria-pressed={!!model.first}
                          title="agy 启动时使用列表中的第一个模型"
                          onClick={() => void edit("first", model.id)}
                        >
                          {model.first ? "取消默认" : "设为默认"}
                        </button>
                      )}
                      {!view.passthrough && (
                        <button
                          className="text-button"
                          disabled={busy}
                          onClick={() => {
                            setPicker(model.id);
                            setAdding(false);
                            setCustom(null);
                            setSearch(model.id);
                          }}
                        >
                          指定来源
                        </button>
                      )}
                      {!view.passthrough && model.pinned && (
                        <button
                          className="text-button"
                          disabled={busy}
                          onClick={() => void edit("unpin", model.id)}
                        >
                          取消指定
                        </button>
                      )}
                      {!view.passthrough && model.manual && (
                        <button
                          className="text-button"
                          disabled={busy}
                          onClick={() => void edit("remove", model.id)}
                        >
                          移除
                        </button>
                      )}
                    </div>
                  </div>
                  {custom?.id === model.id && parameters}
                  {picker === model.id && searcher}
                </li>
              ))}
            </ul>
          ) : (
            <p className="group model-empty">
              尚无模型。刷新供应商，或添加明确的模型 ID。
            </p>
          )}
          <div className="model-provider-status">
            {view.providers.map((p) => (
              <button
                key={p.id}
                disabled={busy}
                title={p.error ?? "刷新此供应商"}
                onClick={() =>
                  void run(() =>
                    command("refresh_gateway_models", {
                      clientId,
                      providerIds: [p.id],
                    }),
                  )
                }
              >
                <span>{p.name}</span>
                <span
                  className={p.stale || p.error ? "model-deviation" : "muted"}
                >
                  {p.stale
                    ? "配置已变更，需刷新"
                    : p.error
                      ? "获取失败"
                      : p.checkedAt
                        ? `已获取 ${new Date(p.checkedAt * 1000).toLocaleTimeString()}`
                        : "尚未获取"}
                </span>
              </button>
            ))}
          </div>
        </>
      )}
    </section>
  );
}
