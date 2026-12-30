import { tr } from "./i18n";
import { useEffect, useId, useState, type ReactNode } from "react";
import { command } from "./bridge";
import { isDeepSeekOfficial } from "./deepseek-host";
import type { Receiving } from "./gateway-routing";
import ProviderAbilities from "./ProviderAbilities";
import {
  offered,
  webTools,
  type ChangeValues,
  type ProviderValues,
} from "./provider-draft";
import { EFFORT_ORDER, type ClientId, type Provider } from "./types";

/** The conversations a queued provider may be kept to, as the form offers them. */
const RECEIVING: [Receiving, string][] = [
  ["all", tr`全部对话`],
  ["new", tr`只接新对话`],
  ["compacted", tr`只接压缩后的对话`],
  ["both", tr`新对话与压缩后的对话`],
];

/** What is said of the model and effort each kind of request is taken over with. */
const TAKEOVERS = {
  compaction: {
    model: tr`压缩模型`,
    modelHint: tr`填写后，不论客户端请求什么模型，压缩请求都改用该模型；留空则沿用客户端请求的模型`,
    effort: tr`压缩思考强度`,
    effortHint: tr`选定后，压缩请求改用该思考强度，不沿用原线程的；跟随客户端则不改动`,
  },
  auxiliary: {
    model: tr`辅助模型`,
    modelHint: tr`填写后，不论客户端请求什么模型，辅助请求都改用该模型；留空则沿用客户端请求的模型`,
    effort: tr`辅助思考强度`,
    effortHint: tr`选定后，辅助请求改用该思考强度，不沿用原线程的；跟随客户端则不改动`,
  },
  // A search has no thread whose effort it would otherwise keep.
  webSearch: {
    model: tr`搜索模型`,
    modelHint: tr`填写后，不论客户端请求什么模型，网络搜索请求都改用该模型；留空则沿用客户端请求的模型`,
    effort: tr`搜索思考强度`,
    effortHint: tr`选定后，网络搜索请求改用该思考强度；跟随客户端则不改动`,
  },
};

/** The provider's listed models, as suggestions: none where they cannot be read. */
function useSuggestions(clientId: ClientId, providerId: string | undefined, wanted: boolean) {
  const [models, setModels] = useState<string[]>([]);
  useEffect(() => {
    if (!providerId || !wanted) return;
    let gone = false;
    void (async () => {
      // The saved list shows at once; the provider's current one replaces it.
      for (const force of [false, true]) {
        try {
          const catalog = await command("list_provider_models", {
            clientId,
            providerId,
            force,
          });
          if (gone) return;
          setModels(catalog.models);
        } catch {
          // Suggestions only: the model stays typeable without them.
        }
      }
    })();
    return () => {
      gone = true;
    };
  }, [clientId, providerId, wanted]);
  return models;
}

/** One use to a row: whether the provider serves it, and what with. */
function Use({
  label,
  title,
  checked,
  busy,
  onChange,
  children,
}: {
  label: string;
  title: string;
  checked: boolean;
  busy: boolean;
  onChange: (checked: boolean) => void;
  /** Set once it is served. */
  children?: ReactNode;
}) {
  return (
    <div className="provider-use">
      <label className="provider-use-name" title={title}>
        <input
          type="checkbox"
          checked={checked}
          disabled={busy}
          onChange={(e) => onChange(e.target.checked)}
        />
        <span>{label}</span>
      </label>
      {checked && children}
    </div>
  );
}

/** What a provider is used for: the conversations it takes, and what it serves in place of the queue. */
export default function ProviderUses({
  clientId,
  item,
  values,
  change,
  busy,
}: {
  clientId: ClientId;
  item?: Provider;
  values: ProviderValues;
  change: ChangeValues;
  busy: boolean;
}) {
  const has = offered(clientId, values.protocol);
  const { search, fetch } = webTools(values);
  const suggestions = useId();
  const models = useSuggestions(
    clientId,
    item?.id,
    (has.takeover && (values.takeCompaction || values.takeAuxiliary)) ||
      (has.search && has.searchModel && search),
  );
  // The efforts a takeover may name, weakest first as the client's API spells
  // them, then the saved and the chosen one where they are not among them.
  // Claude's have "none", which switches thinking off, at DeepSeek's own
  // address alone: Anthropic's models mostly refuse it.
  const efforts = (...held: (string | undefined)[]) => {
    const known: readonly string[] =
      clientId === "claude"
        ? [
            ...(isDeepSeekOfficial(values.baseUrl) ? ["none"] : []),
            "low",
            "medium",
            "high",
            "xhigh",
            "max",
          ]
        : EFFORT_ORDER;
    return [
      ...known,
      ...new Set(
        held.filter(
          (effort): effort is string => !!effort && !known.includes(effort),
        ),
      ),
    ];
  };
  // The model and effort a takeover sends its requests with.
  const takeoverModel = (kind: keyof typeof TAKEOVERS) => {
    const says = TAKEOVERS[kind],
      model = `${kind}Model` as const,
      effort = `${kind}Effort` as const;
    return (
      <>
        <label className="provider-use-field" title={says.modelHint}>
          <span>{tr`模型`}</span>
          <input
            type="text"
            aria-label={says.model}
            list={models.length ? suggestions : undefined}
            maxLength={256}
            spellCheck={false}
            value={values[model]}
            disabled={busy}
            placeholder={tr`沿用客户端`}
            onChange={(e) => change({ [model]: e.target.value })}
          />
        </label>
        <label className="provider-use-field" title={says.effortHint}>
          <span>{tr`强度`}</span>
          <select
            aria-label={says.effort}
            value={values[effort]}
            disabled={busy}
            onChange={(e) => change({ [effort]: e.target.value })}
          >
            <option value="">{tr`跟随客户端`}</option>
            {efforts(item?.[effort], values[effort]).map((level) => (
              <option key={level} value={level}>
                {level}
              </option>
            ))}
          </select>
        </label>
      </>
    );
  };
  // Which conversations an ordinary provider takes.
  const receive = has.receiving && (
    <>
      <label className="provider-use-field provider-use-receiving">
        <span>{tr`接收`}</span>
        <select
          aria-label={tr`接收`}
          value={values.receiving}
          disabled={busy}
          onChange={(e) => change({ receiving: e.target.value as Receiving })}
        >
          {RECEIVING.filter(
            ([id]) => has.takeover || id === "all" || id === "new",
          ).map(([id, label]) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
      </label>
      <small className="muted provider-use-note">
        {tr`接收范围只在自动模式生效`}
      </small>
    </>
  );
  return (
    <>
      {models.length > 0 && (
        <datalist id={suggestions}>
          {models.map((model) => (
            <option key={model} value={model} />
          ))}
        </datalist>
      )}
      {has.special ? (
        <Use
          label={tr`普通对话`}
          title={tr`取消后，本供应商只处理下面勾选的请求，不接普通对话`}
          checked={values.ordinary}
          busy={busy}
          onChange={(ordinary) => change({ ordinary })}
        >
          {receive}
        </Use>
      ) : (
        <div className="provider-use">
          <span className="provider-use-name">{tr`普通对话`}</span>
          {receive || (
            <span className="muted provider-use-note">{tr`全部对话`}</span>
          )}
        </div>
      )}
      {has.takeover && (
        <>
          <Use
            label={tr`压缩请求`}
            title={tr`勾选后，本供应商加入压缩队列：压缩请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列`}
            checked={values.takeCompaction}
            busy={busy}
            onChange={(takeCompaction) => change({ takeCompaction })}
          >
            {takeoverModel("compaction")}
          </Use>
          <Use
            label={tr`辅助请求`}
            title={tr`勾选后，本供应商加入辅助队列：自动审批、标题、摘要、记忆等非主对话请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列`}
            checked={values.takeAuxiliary}
            busy={busy}
            onChange={(takeAuxiliary) => change({ takeAuxiliary })}
          >
            {takeoverModel("auxiliary")}
            {has.review && (
              <label
                className="provider-use-note provider-use-name"
                title={tr`勾选后，命令自动审批不按接管交给本供应商：由其他承接方处理，没有时按普通请求选路`}
              >
                <input
                  type="checkbox"
                  checked={values.skipsReview}
                  disabled={busy}
                  onChange={(e) => change({ skipsReview: e.target.checked })}
                />
                <span>{tr`不含命令审批`}</span>
              </label>
            )}
          </Use>
        </>
      )}
      {has.search && (
        <Use
          label={tr`网络搜索`}
          title={
            clientId === "grok"
              ? tr`勾选后，本供应商加入搜索队列：客户端搜索工具发出的网络搜索请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网络搜索时勾选。Grok 的搜索模型需指向 vela 或 vela/<模型 ID>（config.toml 的 [models] web_search），搜索请求才会经过网关`
              : tr`勾选后，本供应商加入搜索队列：客户端搜索工具发出的网络搜索请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网络搜索时勾选`
          }
          checked={search}
          busy={busy}
          onChange={(takeWebSearch) => change({ takeWebSearch })}
        >
          {has.searchModel && takeoverModel("webSearch")}
        </Use>
      )}
      {has.tools && (
        <Use
          label={tr`网页抓取`}
          title={tr`勾选后，本供应商加入抓取队列：客户端抓取工具发出的网页抓取请求按列表顺序交给队列里的供应商，都未能完成时回到普通队列。请只在供应商支持网页抓取时勾选`}
          checked={fetch}
          busy={busy}
          onChange={(takeWebFetch) => change({ takeWebFetch })}
        />
      )}
      {item?.abilities && (
        <ProviderAbilities
          clientId={clientId}
          protocol={values.protocol}
          saved={item.abilities}
          modes={values.abilities}
          busy={busy}
          set={(ability, mode) =>
            change(({ abilities }) => ({
              abilities: { ...abilities, [ability]: mode },
            }))
          }
        />
      )}
    </>
  );
}
