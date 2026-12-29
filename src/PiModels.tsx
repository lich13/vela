import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useTransientError } from "./transient-error";
import type { Json, Path } from "./claude-settings";
import {
  SecretInput,
  Setting,
  SubTabs,
  secretRow,
  sourceOnly,
  type Editing,
} from "./config-controls";
import { JsonNode, jsonEditing } from "./ConfigJson";
import { jsonc, piDocument, piSecret } from "./pi-config";
import { piHiddenKey, piNodes } from "./pi-gateway";

const apis: [string, string][] = [
  ["openai-completions", "OpenAI Chat Completions"],
  ["openai-responses", "OpenAI Responses"],
  ["anthropic-messages", "Anthropic Messages"],
  ["google-generative-ai", "Google Generative AI"],
];

/** What each `compat` key changes, from pi 1.9.0's models reference. */
const compatHints: Record<string, string> = {
  supportsStore: "是否支持 store 字段，默认按地址判断",
  supportsDeveloperRole: "系统消息是否改用 developer 角色发送",
  supportsReasoningEffort: "是否支持 reasoning_effort，默认按地址判断",
  supportsUsageInStreaming: "流式响应是否支持 stream_options.include_usage",
  supportsFinishReason: "流式响应是否带 finish_reason",
  maxTokensField: "输出上限所用字段：max_completion_tokens 或 max_tokens",
  requiresToolResultName: "工具结果是否必须带 name 字段",
  requiresAssistantAfterToolResult: "工具结果后的用户消息前是否需要一条助手消息",
  requiresNonNullAssistantContent: "无文字的助手消息是否须发送空字符串而非 null",
  requiresToolsWithToolHistory: "历史含工具调用时，无工具的请求是否须带空 tools",
  requiresThinkingAsText: "思考块是否须转成带 <thinking> 标记的文字",
  requiresReasoningContentOnAssistantMessages:
    "开启推理时回放的助手消息是否都须带空 reasoning_content",
  thinkingFormat:
    "思考参数格式，如 openai、openrouter、deepseek、qwen、chat-template；默认按地址判断",
  chatTemplateKwargs: "thinkingFormat 为 chat-template 时发送的 chat_template_kwargs",
  chatTemplateArgs: "thinkingFormat 为 baseten 时发送的 chat_template_args",
  openRouterRouting: "OpenRouter 上游路由偏好",
  vercelGatewayRouting: "Vercel AI Gateway 上游路由偏好",
  zaiToolStream: "z.ai 是否支持顶层 tool_stream",
  thinkingTokenBudgetField: "限制推理 token 的顶层字段",
  supportsThinkingTokenBudget: "同 thinkingTokenBudgetField 设为 thinking_token_budget",
  supportsOpenAIGrammarTools: "是否支持带 Lark 或正则语法的 OpenAI 自定义工具",
  supportsMidConvoSystemMessages: "对话中途是否接受系统消息",
  supportsMidConvoToolAdditions: "对话中途的系统消息是否可以加入工具",
  supportsMidConvoToolChanges: "对话中途是否可以增减工具",
  supportsMidConvoEffort: "对话中途改思考等级时是否保留提示缓存",
  supportsStrictMode: "工具定义是否支持 strict 字段",
  supportsStrictTools: "是否支持 Anthropic 严格工具 schema",
  cacheControlFormat: "提示缓存标记约定，anthropic 为 cache_control",
  sendSessionAffinityHeaders: "是否发送会话亲和信息以提高缓存命中",
  sessionAffinityFormat: "会话亲和请求头格式",
  promptCacheKeyMode: "prompt_cache_key 字段：auto、enabled 或 disabled",
  supportsLongCacheRetention: "是否支持长时提示缓存",
  vllmPriority: "vLLM 调度优先级，越小越先处理",
  supportsAdditionalTools: "是否支持消息锚定的 additional_tools",
  supportsToolSearch: "是否支持客户端执行的工具搜索",
  supportsExplicitPromptCacheMode: "是否接受 prompt_cache_options",
  supportsMaxOutputTokens: "是否接受 max_output_tokens",
  supportsEagerToolInputStreaming: "是否接受工具参数的即时流式输出",
  supportsCacheControlOnTools: "工具定义上是否支持 cache_control",
  supportsTemperature: "是否接受 temperature 字段",
  forceAdaptiveThinking: "是否强制使用自适应思考格式",
  allowEmptySignature: "是否原样回放空的思考签名",
};
const describeCompat = (path: Path) =>
  path.at(-1) === "compat"
    ? "与标准 API 行为的差异，按协议取用；模型的设置优先"
    : path.at(-2) === "compat"
      ? compatHints[String(path.at(-1))]
      : undefined;

const prices: [string, string][] = [
  ["input", "输入价"],
  ["output", "输出价"],
  ["cacheRead", "缓存读"],
  ["cacheWrite", "缓存写"],
];

const object = (value: Json | undefined) =>
  value && typeof value === "object" && !Array.isArray(value)
    ? value
    : undefined;

/**
 * A text value; left empty, the key goes and the default applies. The key
 * stays in place while the field is being retyped.
 */
function Text({
  path,
  editing,
  label,
  placeholder,
  required,
}: {
  path: Path;
  editing: Editing;
  label: string;
  placeholder?: string;
  /** The key cannot go: an emptied field writes nothing. */
  required?: boolean;
}) {
  const value = editing.get(path);
  const [draft, setDraft] = useState<string | null>(null);
  const secret = editing.secret(path);
  if (value !== undefined && typeof value !== "string")
    return secret ? (
      secretRow
    ) : (
      <code title={JSON.stringify(value)}>{JSON.stringify(value)}</code>
    );
  const Input = secret ? SecretInput : "input";
  return (
    <Input
      aria-label={label}
      type={secret ? "password" : "text"}
      autoComplete="off"
      spellCheck={false}
      placeholder={placeholder}
      value={draft ?? value ?? ""}
      onBlur={() => {
        if (draft === "" && !required) editing.change(path, undefined);
        setDraft(null);
      }}
      onChange={(e) => {
        const v = e.target.value;
        setDraft(v);
        if (v !== "") editing.change(path, v);
      }}
    />
  );
}

/** A number; `whole` ones are above zero, prices from zero up with decimals. */
function Amount({
  path,
  editing,
  label,
  placeholder,
  whole,
  write,
}: {
  path: Path;
  editing: Editing;
  label: string;
  placeholder?: string;
  whole?: boolean;
  /** Where the number goes, when not at `path` itself. */
  write?: (n: number) => void;
}) {
  const value = editing.get(path);
  const [draft, setDraft] = useState<string | null>(null);
  if (value !== undefined && typeof value !== "number")
    return <code title={JSON.stringify(value)}>{JSON.stringify(value)}</code>;
  return (
    <input
      aria-label={label}
      type="number"
      min={whole ? 1 : 0}
      step={whole ? 1 : "any"}
      placeholder={placeholder}
      value={draft ?? (value === undefined ? "" : String(value))}
      onBlur={() => {
        // A price is all four rates or none, so one is not taken away alone.
        if (draft?.trim() === "" && !write) editing.change(path, undefined);
        setDraft(null);
      }}
      onChange={(e) => {
        const v = e.target.value;
        setDraft(v);
        if (v.trim() === "") return;
        const n = Number(v);
        if (!Number.isFinite(n) || (whole ? !Number.isInteger(n) || n < 1 : n < 0))
          return;
        if (write) write(n);
        else editing.change(path, n);
      }}
    />
  );
}

/** The API a provider or model speaks; one not listed stays as written. */
function Api({
  path,
  editing,
  label,
  inherit,
}: {
  path: Path;
  editing: Editing;
  label: string;
  /** What an unset value means. */
  inherit: string;
}) {
  const value = editing.get(path);
  const listed = apis.some(([api]) => api === value);
  return (
    <select
      aria-label={label}
      value={value === undefined ? "" : String(value)}
      onChange={(e) => editing.change(path, e.target.value || undefined)}
    >
      <option value="">{inherit}</option>
      {value !== undefined && !listed && (
        <option value={String(value)}>{`未列出（${String(value)}）`}</option>
      )}
      {apis.map(([api, name]) => (
        <option key={api} value={api}>
          {name}
        </option>
      ))}
    </select>
  );
}

function Models({ path, editing }: { path: Path; editing: Editing }) {
  const value = editing.get(path);
  const [id, setId] = useState("");
  if (value !== undefined && !Array.isArray(value)) return sourceOnly;
  const models = value ?? [];
  const valid =
    id.trim() !== "" &&
    !models.some((m) => object(m)?.id === id.trim());
  return (
    <section className="settings-list-group">
      <h3 title="该 provider 下的模型；只填 ID 时其余取默认">模型</h3>
      {models.length > 0 && (
        <div className="pi-model-table">
          <table>
            <thead>
              <tr>
                <th title="发给 API 的模型 ID">ID</th>
                <th title="显示名称，也可被 --model 匹配">名称</th>
                <th title="覆盖 provider 的协议">协议</th>
                <th title="覆盖 provider 的地址">地址</th>
                <th title="是否支持思考">推理</th>
                <th title="是否接受图片输入">图片</th>
                <th title="上下文窗口（token），默认 128000">上下文</th>
                <th title="最大输出（token），默认 16384">输出上限</th>
                {prices.map(([key, name]) => (
                  <th key={key} title={`${name}（美元 / 百万 token）`}>
                    {name}
                  </th>
                ))}
                <th />
              </tr>
            </thead>
            <tbody>
              {models.map((model, i) => {
                const at = [...path, i];
                const row = object(model);
                const name = typeof row?.id === "string" ? row.id : `${i + 1}`;
                const cost = object(row?.cost);
                return (
                  <tr key={i}>
                    {!row ? (
                      <td colSpan={12}>{sourceOnly}</td>
                    ) : (
                      <>
                        <td>
                          <Text
                            path={[...at, "id"]}
                            editing={editing}
                            label={`模型 ${name} ID`}
                            required
                          />
                        </td>
                        <td>
                          <Text
                            path={[...at, "name"]}
                            editing={editing}
                            label={`模型 ${name} 名称`}
                          />
                        </td>
                        <td>
                          <Api
                            path={[...at, "api"]}
                            editing={editing}
                            label={`模型 ${name} 协议`}
                            inherit="同 provider"
                          />
                        </td>
                        <td>
                          <Text
                            path={[...at, "baseUrl"]}
                            editing={editing}
                            label={`模型 ${name} 地址`}
                            placeholder="同 provider"
                          />
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            aria-label={`模型 ${name} 推理`}
                            checked={row.reasoning === true}
                            onChange={(e) =>
                              editing.change(
                                [...at, "reasoning"],
                                e.target.checked || undefined,
                              )
                            }
                          />
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            aria-label={`模型 ${name} 图片输入`}
                            checked={
                              Array.isArray(row.input) &&
                              row.input.includes("image")
                            }
                            onChange={(e) =>
                              editing.change(
                                [...at, "input"],
                                e.target.checked ? ["text", "image"] : undefined,
                              )
                            }
                          />
                        </td>
                        <td>
                          <Amount
                            path={[...at, "contextWindow"]}
                            editing={editing}
                            label={`模型 ${name} 上下文`}
                            placeholder="128000"
                            whole
                          />
                        </td>
                        <td>
                          <Amount
                            path={[...at, "maxTokens"]}
                            editing={editing}
                            label={`模型 ${name} 输出上限`}
                            placeholder="16384"
                            whole
                          />
                        </td>
                        {prices.map(([key, label]) => (
                          <td key={key}>
                            <Amount
                              path={[...at, "cost", key]}
                              editing={editing}
                              label={`模型 ${name} ${label}`}
                              // pi takes a price only with all four rates.
                              write={(n) =>
                                cost
                                  ? editing.change([...at, "cost", key], n)
                                  : editing.change([...at, "cost"], {
                                      input: 0,
                                      output: 0,
                                      cacheRead: 0,
                                      cacheWrite: 0,
                                      [key]: n,
                                    })
                              }
                            />
                          </td>
                        ))}
                      </>
                    )}
                    <td>
                      <button
                        className="icon-button"
                        aria-label={`删除模型 ${name}`}
                        onClick={() => editing.change(at, undefined)}
                      >
                        <Trash2 size={14} />
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      <form
        className="settings-list-row"
        onSubmit={(e) => {
          e.preventDefault();
          if (!valid) return;
          const model = { id: id.trim() };
          if (value) editing.change([...path, models.length], model);
          else editing.change(path, [model]);
          setId("");
        }}
      >
        <input
          aria-label="新模型 ID"
          placeholder="模型 ID"
          autoComplete="off"
          spellCheck={false}
          value={id}
          onChange={(e) => setId(e.target.value)}
        />
        <button className="icon-button" aria-label="确认添加模型" disabled={!valid}>
          <Plus size={15} />
        </button>
      </form>
    </section>
  );
}

/** The gateway's node, as it stands: only the gateway page changes it. */
function Managed({ provider }: { provider: { [key: string]: Json } }) {
  const models = Array.isArray(provider.models) ? provider.models : [];
  const text = (value: Json | undefined) =>
    typeof value === "string" ? value : "默认";
  return (
    <div className="pi-managed-node" aria-label="Vela 网关节点">
      <h3 className="settings-section">由 Vela 网关管理</h3>
      <div className="setting-row">
        <span>地址</span>
        <div className="setting-value">
          <code>{text(provider.baseUrl)}</code>
        </div>
      </div>
      <div className="setting-row">
        <span>协议</span>
        <div className="setting-value">
          <code>{text(provider.api)}</code>
        </div>
      </div>
      <div className="setting-row">
        <span>Key</span>
        <div className="setting-value">
          <span className="config-readonly">
            {provider.apiKey === undefined ? (
              "未设置"
            ) : provider.apiKey === piHiddenKey ? (
              // Rust keeps the key: there is nothing here to show.
              "已设置，不在页面显示"
            ) : (
              <>
                <code>••••••••</code>已设置
              </>
            )}
          </span>
        </div>
      </div>
      <div className="setting-row">
        <span>模型</span>
        <div className="setting-value pi-managed-models">
          {models.map((model, i) => (
            <code key={i}>{String(object(model)?.id ?? "")}</code>
          ))}
        </div>
      </div>
    </div>
  );
}

function Provider({
  id,
  provider,
  editing,
}: {
  id: string;
  provider: { [key: string]: Json };
  editing: Editing;
}) {
  const at = ["providers", id];
  const overrides = object(provider.modelOverrides);
  return (
    <>
      <div className="setting-row">
        <label title="显示名称">名称</label>
        <div className="setting-value">
          <Text path={[...at, "name"]} editing={editing} label={`${id} 名称`} />
        </div>
      </div>
      <div className="setting-row">
        <label title="API 地址，也用于该 provider 的内置模型">地址</label>
        <div className="setting-value">
          <Text
            path={[...at, "baseUrl"]}
            editing={editing}
            label={`${id} 地址`}
          />
        </div>
      </div>
      <div className="setting-row">
        <label title="该 provider 模型使用的 API 协议">协议</label>
        <div className="setting-value">
          <Api
            path={[...at, "api"]}
            editing={editing}
            label={`${id} 协议`}
            inherit="默认"
          />
        </div>
      </div>
      <div className="setting-row">
        <label title="Key 原文、$环境变量名或 !命令输出">Key</label>
        <div className="setting-value">
          <Text path={[...at, "apiKey"]} editing={editing} label={`${id} Key`} />
        </div>
      </div>
      <Setting
        field={{
          path: [...at, "authHeader"],
          label: "Bearer 认证",
          kind: "boolean",
          initial: false,
          hint: "以 Authorization: Bearer 发送 Key",
        }}
        editing={editing}
      />
      <Setting
        field={{
          path: [...at, "headers"],
          label: "自定义请求头",
          kind: "map",
          hint: "请求头的值写法同 Key",
        }}
        editing={editing}
      />
      <JsonNode
        path={[...at, "compat"]}
        value={provider.compat ?? {}}
        editing={editing}
        describe={describeCompat}
      />
      <Models path={[...at, "models"]} editing={editing} />
      {provider.modelOverrides !== undefined && (
        <div className="setting-row">
          <span title="覆盖内置模型的设置，键为模型 ID">模型覆盖</span>
          <div className="setting-value">
            {overrides && (
              <span className="node-count">{Object.keys(overrides).length}</span>
            )}
            {sourceOnly}
          </div>
        </div>
      )}
    </>
  );
}

/** pi's models.json as a form: its providers, each with its models. */
export default function PiModels({
  text,
  onChange,
  managedNode,
}: {
  text: string;
  onChange: (text: string) => void;
  /** The file holds the gateway's node. */
  managedNode: boolean;
}) {
  const [picked, setPicked] = useState<string | null>(null),
    [adding, setAdding] = useState(""),
    [error, setError] = useTransientError();
  const value = piDocument(text, "models");
  if (!value)
    return (
      <div className="banner error" role="alert">
        请在 JSON 编辑器中修正配置
      </div>
    );
  const editing = jsonEditing(text, onChange, setError, {
    jsonc: jsonc("models"),
    secret: piSecret,
  });
  const providers = object(value.providers);
  const ids = providers ? Object.keys(providers) : [];
  const shown = picked !== null && ids.includes(picked) ? picked : ids[0];
  const managed = (id: string) => managedNode && piNodes.includes(id);
  const fresh = adding.trim();
  const valid =
    /^[A-Za-z0-9][\w.-]*$/.test(fresh) &&
    !piNodes.includes(fresh) &&
    !ids.includes(fresh);
  const provider = shown === undefined ? undefined : object(providers?.[shown]);
  return (
    <div className="claude-settings pi-models">
      {ids.length > 0 && (
        <SubTabs
          label="provider"
          tabs={ids}
          titles={ids.map((id) => (managed(id) ? "由 Vela 网关管理" : undefined))}
          shown={ids.indexOf(shown!)}
          onPick={(i) => setPicked(ids[i])}
        />
      )}
      <div className="settings-content">
        {error && (
          <div className="inline-error" role="alert">
            {error}
          </div>
        )}
        {value.providers !== undefined && !providers ? (
          sourceOnly
        ) : shown === undefined ? (
          <div className="empty">暂无 provider</div>
        ) : managed(shown) ? (
          provider && <Managed provider={provider} />
        ) : (
          <>
            <div className="json-node-title">
              <span>{shown}</span>
              <button
                className="icon-button"
                aria-label={`删除 provider ${shown}`}
                onClick={() => editing.change(["providers", shown], undefined)}
              >
                <Trash2 size={14} />
              </button>
            </div>
            {provider ? (
              <Provider id={shown} provider={provider} editing={editing} />
            ) : (
              sourceOnly
            )}
          </>
        )}
        {(providers || value.providers === undefined) && (
          <form
            className="settings-list-row"
            onSubmit={(e) => {
              e.preventDefault();
              if (!valid) return;
              editing.change(["providers", fresh], {});
              setPicked(fresh);
              setAdding("");
            }}
          >
            <input
              aria-label="新 provider ID"
              placeholder="provider ID"
              autoComplete="off"
              spellCheck={false}
              value={adding}
              onChange={(e) => setAdding(e.target.value)}
            />
            <button
              className="secondary"
              aria-label="添加 provider"
              disabled={!valid}
            >
              <Plus size={14} />
              添加 provider
            </button>
          </form>
        )}
      </div>
    </div>
  );
}
