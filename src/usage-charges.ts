import { localeTag, tr } from "./i18n";
import { OPERATION_UNITS, TOOL_OPERATIONS } from "./usage-operations";
import { seconds } from "./usage-format";
import { numeric, type Attempt } from "./usage-types";

/** What one thing a request used comes to: so many, at so much each. */
export type Charge = {
  id: string;
  name: string;
  /** The part of the price list its rate is of. */
  band?: string;
  count: string;
  rate: string | null;
  cost: number | null;
  /** Counted and not charged. */
  free?: boolean;
  /** Of the usage field its count is of, where there is one to miss. */
  field?: string;
  /** Part of the line above it. */
  within?: boolean;
};

/** A rate, or a cost worked out by one, with every digit that tells. */
export const rateText = (dollars: number) =>
  `$${dollars.toLocaleString(localeTag(), { maximumFractionDigits: 8 })}`;

const TOOLS: Record<string, string> = {
  web_search: tr`网页搜索`,
  x_search: tr`X 搜索`,
  x_posts: tr`X 帖子`,
  x_users: tr`X 账号`,
  web_fetch: tr`网页抓取`,
  code_execution: tr`代码执行`,
  grounding_queries: tr`Grounding 查询`,
  grounded_request: tr`Grounding 请求`,
};
const TIERS: Record<string, string> = {
  batches: tr`批处理`,
  flex: tr`弹性`,
  priority: tr`优先`,
  ultrafast: tr`极速`,
  fast: "fast",
};

/** The rate a price holds for `name`, whichever part of the list it is of. */
function rateOf(rates: Record<string, string>, name: string) {
  for (const [key, value] of Object.entries(rates)) {
    const tier = key.match(/_(batches|flex|priority|ultrafast|fast)$/)?.[1];
    const base = tier ? key.slice(0, -tier.length - 1) : key;
    const above = base.match(/_above_(\d+)k_tokens$/);
    if ((above ? base.slice(0, above.index) : base) !== name) continue;
    return {
      each: Number(value),
      band: [
        above && tr`上下文 > ${above[1]}K`,
        // Said once: an attempt is of one tier.
        name === "input_cost_per_token" && tier && TIERS[tier],
      ]
        .filter(Boolean)
        .join(" · "),
    };
  }
  return null;
}

function tokenCharges(a: Attempt): Charge[] {
  const t = a.tokens;
  const rates = a.price?.rates ?? {};
  const line = (
    id: string,
    name: string,
    count: number | null,
    key: string,
    field?: string,
  ): Charge => {
    const rate = rateOf(rates, key);
    return {
      id,
      name,
      field,
      band: rate?.band || undefined,
      count: numeric(count),
      rate: rate && tr`${rateText(rate.each * 1e6)} / 百万`,
      cost: rate && count !== null ? rate.each * count : null,
    };
  };
  // Pictures and sound are part of what went in and came out, at rates of
  // their own; what a provider's tools read to the model is input as well.
  const less = (whole: number | null, ...parts: (number | null | undefined)[]) =>
    whole === null
      ? null
      : Math.max(0, parts.reduce<number>((n, part) => n - (part ?? 0), whole));
  const input = less(
    t.input === null ? null : t.input + (a.toolUse?.toolPromptTokens ?? 0),
    t.imageInput,
    t.audioInput,
  );
  // The hour's cache is told apart where it has a rate of its own.
  const wrote5m = t.cacheWrite5m ?? 0;
  const wrote1h = t.cacheWrite1h ?? 0;
  const wrote = t.cacheWrite ?? (wrote5m + wrote1h || null);
  const hourly = "cache_creation_input_token_cost_above_1hr";
  const long =
    !a.price || rateOf(rates, hourly) ? Math.min(wrote1h, wrote ?? 0) : 0;
  const some = (charge: Charge, count: number | null | undefined) =>
    count ? [charge] : [];
  return [
    line("input", tr`输入`, input, "input_cost_per_token", "input"),
    line(
      "cacheRead",
      tr`缓存读取`,
      t.cacheRead,
      "cache_read_input_token_cost",
      "cache_read",
    ),
    ...(long && long === wrote
      ? []
      : [
          line(
            "cacheWrite",
            long ? tr`缓存写入（5 分钟）` : tr`缓存写入`,
            wrote === null ? null : wrote - long,
            "cache_creation_input_token_cost",
            "cache_write",
          ),
        ]),
    ...some(line("cacheWrite1h", tr`缓存写入（1 小时）`, long, hourly), long),
    line(
      "output",
      tr`输出`,
      less(t.output, t.imageOutput, t.audioOutput),
      "output_cost_per_token",
      "output",
    ),
    ...(t.reasoning == null
      ? []
      : [
          {
            id: "reasoning",
            name: tr`其中推理`,
            count: numeric(t.reasoning),
            rate: null,
            cost: null,
            within: true,
            field: "reasoning",
          },
        ]),
    ...(
      [
        ["input_cost_per_image_token", tr`图片输入`, t.imageInput],
        ["output_cost_per_image_token", tr`图片输出`, t.imageOutput],
        ["input_cost_per_audio_token", tr`音频输入`, t.audioInput],
        ["output_cost_per_audio_token", tr`音频输出`, t.audioOutput],
      ] as const
    ).flatMap(([key, name, count]) =>
      some(line(key, name, count ?? null, key), count),
    ),
  ];
}

/** The tools a model's provider ran for the response. */
function toolCharges(a: Attempt): Charge[] {
  const t = a.toolUse;
  if (!t) return [];
  const items = a.price?.basis?.tool_fees?.items ?? [];
  const counts: [string, number | undefined][] = [
    ["web_search", t.webSearch],
    ["x_search", t.xSearch],
    ["x_posts", t.xPosts],
    ["x_users", t.xUsers],
    ["web_fetch", t.webFetch],
    ["code_execution", t.codeExecution],
    ["grounding_queries", t.groundingQueries],
  ];
  return [
    ...counts.filter(([tool]) => !items.some((item) => item.tool === tool)),
    ...items.map(({ tool, count }) => [tool, count] as const),
  ].flatMap(([tool, count]) => {
    if (!count) return [];
    const rate = items.find((item) => item.tool === tool)?.rate;
    return {
      id: tool,
      name: TOOLS[tool] ?? tool,
      count: tr`${numeric(count)} 次`,
      rate: rate == null ? null : tr`${rateText(Number(rate))} / 次`,
      cost: rate == null ? null : Number(rate) * count,
      free: Boolean(a.price) && rate == null,
    };
  });
}

/**
 * A tool's own request: charged by the request, or by what it served, at a
 * rate for many of its unit.
 */
function requestCharges(a: Attempt): Charge[] {
  const operation = a.operation!;
  const unit = OPERATION_UNITS[operation];
  const rates = a.price?.rates ?? {};
  const each = Object.values(rates)[0];
  const rate = each === undefined ? null : Number(each);
  const quantity = a.price?.basis?.quantity;
  const t = a.toolUse;
  const line = (name: string, count: string, per: string): Charge => ({
    id: operation,
    name,
    count,
    rate: per || null,
    cost:
      rate === null ? null : (rate * (quantity ?? 1)) / (a.price?.basis?.per ?? 1),
  });
  const at = rate === null ? "" : rateText(rate);
  if (unit === "page")
    return t?.pages == null
      ? []
      : [line(tr`页数`, tr`${numeric(t.pages)} 页`, at && tr`${at} / 千页`)];
  if (unit === "second")
    return t?.audioMs == null
      ? []
      : [
          line(
            tr`音频时长`,
            // Charged by the second begun.
            quantity === undefined
              ? seconds(t.audioMs, 3)
              : tr`${numeric(quantity)} 秒`,
            at && tr`${at} / 小时`,
          ),
        ];
  if (unit === "character")
    // A Chinese character is counted as two.
    return t?.characters == null
      ? []
      : [
          line(
            tr`计费字数`,
            tr`${numeric(t.characters)} 字`,
            at && tr`${at} / 万字`,
          ),
        ];
  return a.price
    ? [
        line(
          TOOLS[operation] ?? tr`请求`,
          tr`${numeric(quantity ?? 1)} 次`,
          at && tr`${at} / 次`,
        ),
      ]
    : [];
}

/** All an attempt is charged for, line by line. */
export const chargesOf = (a: Attempt): Charge[] =>
  a.operation && TOOL_OPERATIONS.has(a.operation)
    ? requestCharges(a)
    : [...tokenCharges(a), ...toolCharges(a)];
