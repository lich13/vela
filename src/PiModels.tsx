import { slot, tr, woven } from "./i18n";
import { useState } from "react";
import { useTransientError } from "./transient-error";
import type { Json, Path } from "./claude-settings";
import {
  AddRow,
  Box,
  Remove,
  Reset,
  SecretInput,
  Setting,
  SecretRow,
  SourceOnly,
  type Editing,
} from "./config-controls";
import ConfigForm, { setting } from "./ConfigForm";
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
  supportsStore: tr`是否支持 store 字段，默认按地址判断`,
  supportsDeveloperRole: tr`系统消息是否改用 developer 角色发送`,
  supportsReasoningEffort: tr`是否支持 reasoning_effort，默认按地址判断`,
  supportsUsageInStreaming: tr`流式响应是否支持 stream_options.include_usage`,
  supportsFinishReason: tr`流式响应是否带 finish_reason`,
  maxTokensField: tr`输出上限所用字段：max_completion_tokens 或 max_tokens`,
  requiresToolResultName: tr`工具结果是否必须带 name 字段`,
  requiresAssistantAfterToolResult: tr`工具结果后的用户消息前是否需要一条助手消息`,
  requiresNonNullAssistantContent: tr`无文字的助手消息是否须发送空字符串而非 null`,
  requiresToolsWithToolHistory: tr`历史含工具调用时，无工具的请求是否须带空 tools`,
  requiresThinkingAsText: tr`思考块是否须转成带 <thinking> 标记的文字`,
  requiresReasoningContentOnAssistantMessages:
    tr`开启推理时回放的助手消息是否都须带空 reasoning_content`,
  thinkingFormat:
    tr`思考参数格式，如 openai、openrouter、deepseek、qwen、chat-template；默认按地址判断`,
  chatTemplateKwargs: tr`thinkingFormat 为 chat-template 时发送的 chat_template_kwargs`,
  chatTemplateArgs: tr`thinkingFormat 为 baseten 时发送的 chat_template_args`,
  openRouterRouting: tr`OpenRouter 上游路由偏好`,
  vercelGatewayRouting: tr`Vercel AI Gateway 上游路由偏好`,
  zaiToolStream: tr`z.ai 是否支持顶层 tool_stream`,
  thinkingTokenBudgetField: tr`限制推理 token 的顶层字段`,
  supportsThinkingTokenBudget: tr`同 thinkingTokenBudgetField 设为 thinking_token_budget`,
  supportsOpenAIGrammarTools: tr`是否支持带 Lark 或正则语法的 OpenAI 自定义工具`,
  supportsMidConvoSystemMessages: tr`对话中途是否接受系统消息`,
  supportsMidConvoToolAdditions: tr`对话中途的系统消息是否可以加入工具`,
  supportsMidConvoToolChanges: tr`对话中途是否可以增减工具`,
  supportsMidConvoEffort: tr`对话中途改思考等级时是否保留提示缓存`,
  supportsStrictMode: tr`工具定义是否支持 strict 字段`,
  supportsStrictTools: tr`是否支持 Anthropic 严格工具 schema`,
  cacheControlFormat: tr`提示缓存标记约定，anthropic 为 cache_control`,
  sendSessionAffinityHeaders: tr`是否发送会话亲和信息以提高缓存命中`,
  sessionAffinityFormat: tr`会话亲和请求头格式`,
  promptCacheKeyMode: tr`prompt_cache_key 字段：auto、enabled 或 disabled`,
  supportsLongCacheRetention: tr`是否支持长时提示缓存`,
  vllmPriority: tr`vLLM 调度优先级，越小越先处理`,
  supportsAdditionalTools: tr`是否支持消息锚定的 additional_tools`,
  supportsToolSearch: tr`是否支持客户端执行的工具搜索`,
  supportsExplicitPromptCacheMode: tr`是否接受 prompt_cache_options`,
  supportsMaxOutputTokens: tr`是否接受 max_output_tokens`,
  supportsEagerToolInputStreaming: tr`是否接受工具参数的即时流式输出`,
  supportsCacheControlOnTools: tr`工具定义上是否支持 cache_control`,
  supportsTemperature: tr`是否接受 temperature 字段`,
  forceAdaptiveThinking: tr`是否强制使用自适应思考格式`,
  allowEmptySignature: tr`是否原样回放空的思考签名`,
};
const describeCompat = (path: Path) =>
  path.at(-1) === "compat"
    ? settings.compat.hint
    : path.at(-2) === "compat"
      ? compatHints[String(path.at(-1))]
      : undefined;

const prices: [string, string][] = [
  ["input", tr`输入价`],
  ["output", tr`输出价`],
  ["cacheRead", tr`缓存读`],
  ["cacheWrite", tr`缓存写`],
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
      <SecretRow path={path} />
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
        <option value={String(value)}>{tr`未列出（${String(value)}）`}</option>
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
  const models = Array.isArray(value) ? value : [];
  return (
    <Box
      path={path}
      {...settings.models}
      fixed={value !== undefined && !Array.isArray(value)}
      add={
        <AddRow
          label={tr`模型`}
          placeholder={tr`模型 ID`}
          valid={(id) => !models.some((model) => object(model)?.id === id)}
          add={(id) =>
            editing.change(
              value ? [...path, models.length] : path,
              value ? { id } : [{ id }],
            )
          }
        />
      }
    >
      {models.length > 0 && (
        <div className="pi-model-table">
          <table>
            <thead>
              <tr>
                <th title={tr`发给 API 的模型 ID`}>ID</th>
                <th title={tr`显示名称，也可被 --model 匹配`}>{tr`名称`}</th>
                <th title={tr`覆盖 provider 的协议`}>{tr`协议`}</th>
                <th title={tr`覆盖 provider 的地址`}>{tr`地址`}</th>
                <th title={tr`是否支持思考`}>{tr`推理`}</th>
                <th title={tr`是否接受图片输入`}>{tr`图片`}</th>
                <th title={tr`上下文窗口（token），默认 128000`}>{tr`上下文`}</th>
                <th title={tr`最大输出（token），默认 16384`}>{tr`输出上限`}</th>
                {prices.map(([key, name]) => (
                  <th key={key} title={tr`${name}（美元 / 百万 token）`}>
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
                  <tr key={i} {...setting(at)}>
                    {!row ? (
                      <td colSpan={12}>
                        <SourceOnly path={at} />
                      </td>
                    ) : (
                      <>
                        <td>
                          <Text
                            path={[...at, "id"]}
                            editing={editing}
                            label={tr`模型 ${name} ID`}
                            required
                          />
                        </td>
                        <td>
                          <Text
                            path={[...at, "name"]}
                            editing={editing}
                            label={tr`模型 ${name} 名称`}
                          />
                        </td>
                        <td>
                          <Api
                            path={[...at, "api"]}
                            editing={editing}
                            label={tr`模型 ${name} 协议`}
                            inherit={tr`同 provider`}
                          />
                        </td>
                        <td>
                          <Text
                            path={[...at, "baseUrl"]}
                            editing={editing}
                            label={tr`模型 ${name} 地址`}
                            placeholder={tr`同 provider`}
                          />
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            aria-label={tr`模型 ${name} 推理`}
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
                            aria-label={tr`模型 ${name} 图片输入`}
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
                            label={tr`模型 ${name} 上下文`}
                            placeholder="128000"
                            whole
                          />
                        </td>
                        <td>
                          <Amount
                            path={[...at, "maxTokens"]}
                            editing={editing}
                            label={tr`模型 ${name} 输出上限`}
                            placeholder="16384"
                            whole
                          />
                        </td>
                        {prices.map(([key, label]) => (
                          <td key={key}>
                            <Amount
                              path={[...at, "cost", key]}
                              editing={editing}
                              label={tr`模型 ${name} ${label}`}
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
                      <Remove
                        label={tr`删除模型 ${name}`}
                        onClick={() => editing.change(at, undefined)}
                      />
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </Box>
  );
}

/** What every provider can be set to, as the rows and the search call it. */
const settings = {
  name: { label: tr`名称`, hint: tr`显示名称` },
  baseUrl: {
    label: tr`地址`,
    hint: tr`API 地址，也用于该 provider 的内置模型`,
  },
  api: { label: tr`协议`, hint: tr`该 provider 模型使用的 API 协议` },
  apiKey: { label: "Key", hint: tr`Key 原文、$环境变量名或 !命令输出` },
  authHeader: {
    label: tr`Bearer 认证`,
    hint: tr`以 Authorization: Bearer 发送 Key`,
  },
  headers: { label: tr`自定义请求头`, hint: tr`请求头的值写法同 Key` },
  compat: {
    label: "compat",
    hint: tr`与标准 API 行为的差异，按协议取用；模型的设置优先`,
  },
  models: {
    label: tr`模型`,
    hint: tr`该 provider 下的模型；只填 ID 时其余取默认`,
  },
};

/** The gateway's node, as it stands: only the gateway page changes it. */
function Managed({ provider }: { provider: { [key: string]: Json } }) {
  const models = Array.isArray(provider.models) ? provider.models : [];
  const text = (value: Json | undefined) =>
    typeof value === "string" ? value : tr`默认`;
  return (
    <section aria-label={tr`Vela 网关节点`}>
      <h3>{tr`由 Vela 网关管理`}</h3>
      <div className="group">
        <div className="group-row setting-row">
          <span>{tr`地址`}</span>
          <div className="setting-value">
            <code>{text(provider.baseUrl)}</code>
          </div>
        </div>
        <div className="group-row setting-row">
          <span>{tr`协议`}</span>
          <div className="setting-value">
            <code>{text(provider.api)}</code>
          </div>
        </div>
        <div className="group-row setting-row">
          <span>Key</span>
          <div className="setting-value">
            <span className="config-readonly">
              {provider.apiKey === undefined ? (
                tr`未设置`
              ) : provider.apiKey === piHiddenKey ? (
                // Rust keeps the key: there is nothing here to show.
                tr`已设置，不在页面显示`
              ) : (
                woven(tr`${slot(0)} 已设置`, <code>••••••••</code>)
              )}
            </span>
          </div>
        </div>
        <div className="group-row setting-row">
          <span>{tr`模型`}</span>
          <div className="setting-value pi-managed-models">
            {models.map((model, i) => (
              <code key={i}>{String(object(model)?.id ?? "")}</code>
            ))}
          </div>
        </div>
      </div>
    </section>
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
  const models = object(provider.modelOverrides);
  return (
    <>
      <section>
        <div className="group">
          {(["name", "baseUrl", "api", "apiKey"] as const).map((key) => {
            const { label, hint } = settings[key];
            const field = {
              path: [...at, key],
              editing,
              label: `${id} ${label}`,
            };
            return (
              <div
                className="group-row setting-row"
                key={key}
                {...setting(field.path, { own: true })}
              >
                <label title={hint}>{label}</label>
                <div className="setting-value">
                  {key === "api" ? (
                    <Api {...field} inherit={tr`默认`} />
                  ) : (
                    <Text {...field} />
                  )}
                  <Reset
                    name={field.label}
                    path={field.path}
                    editing={editing}
                  />
                </div>
              </div>
            );
          })}
          <Setting
            field={{
              ...settings.authHeader,
              path: [...at, "authHeader"],
              kind: "boolean",
              initial: false,
            }}
            editing={editing}
          />
        </div>
      </section>
      <Setting
        field={{ ...settings.headers, path: [...at, "headers"], kind: "map" }}
        editing={editing}
      />
      <div className="group">
        <JsonNode
          path={[...at, "compat"]}
          value={provider.compat ?? {}}
          editing={editing}
          describe={describeCompat}
        />
      </div>
      <Models path={[...at, "models"]} editing={editing} />
      {provider.modelOverrides !== undefined && (
        <div className="group">
          <div
            className="group-row setting-row"
            {...setting([...at, "modelOverrides"])}
          >
            <span title={tr`覆盖内置模型的设置，键为模型 ID`}>{tr`模型覆盖`}</span>
            <div className="setting-value">
              {models && (
                <span className="node-count">{Object.keys(models).length}</span>
              )}
              <SourceOnly path={[...at, "modelOverrides"]} />
            </div>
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
  const [error, setError] = useTransientError();
  const value = piDocument(text, "models");
  if (!value)
    return (
      <div className="banner error" role="alert">
        {tr`请在 JSON 编辑器中修正配置`}
      </div>
    );
  const editing = jsonEditing(text, onChange, setError, {
    jsonc: jsonc("models"),
    secret: piSecret,
  });
  const providers = object(value.providers);
  const ids = providers ? Object.keys(providers) : [];
  const managed = (id: string) => managedNode && piNodes.includes(id);
  return (
    <ConfigForm
      label="provider"
      editing={editing}
      groups={ids.map((id) => [id, id] as const)}
      entries={() =>
        ids.filter((id) => !managed(id)).flatMap((id) =>
          Object.entries(settings).map(([key, names]) => ({
            group: id,
            path: ["providers", id, key],
            ...names,
          })),
        )
      }
    >
      {({ group: shown, pick }) => {
        const provider =
          shown === undefined ? undefined : object(providers?.[shown]);
        return (
          <>
            {error && (
              <p className="inline-error" role="alert">
                {error}
              </p>
            )}
            {value.providers !== undefined && !providers ? (
              <SourceOnly path={["providers"]} />
            ) : shown === undefined ? (
              <div className="empty">{tr`暂无 provider`}</div>
            ) : managed(shown) ? (
              provider && <Managed provider={provider} />
            ) : (
              <>
                <div className="config-title">
                  <h2>{shown}</h2>
                  <Remove
                    label={tr`删除 provider ${shown}`}
                    onClick={() =>
                      editing.change(["providers", shown], undefined)
                    }
                  />
                </div>
                {provider ? (
                  <Provider id={shown} provider={provider} editing={editing} />
                ) : (
                  <SourceOnly path={["providers", shown]} />
                )}
              </>
            )}
            {(providers || value.providers === undefined) && (
              <section>
                <h3>{tr`添加 provider`}</h3>
                <div className="group">
                  <AddRow
                    label=" provider"
                    placeholder="provider ID"
                    valid={(id) =>
                      /^[A-Za-z0-9][\w.-]*$/.test(id) &&
                      !piNodes.includes(id) &&
                      !ids.includes(id)
                    }
                    add={(id) => {
                      editing.change(["providers", id], {});
                      pick(id);
                    }}
                  />
                </div>
              </section>
            )}
          </>
        );
      }}
    </ConfigForm>
  );
}
