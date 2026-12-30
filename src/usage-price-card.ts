import { localeTag, tr } from "./i18n";

/** What a model costs, as the price sources write it. */
export type Card = Record<string, unknown>;

/** The rates of a card that a request's tokens go by, as they are read. */
export const RATES = [
  ["input_cost_per_token", tr`输入`],
  ["output_cost_per_token", tr`输出`],
  ["cache_read_input_token_cost", tr`缓存读取`],
  ["cache_creation_input_token_cost", tr`缓存写入（5 分钟）`],
  ["cache_creation_input_token_cost_above_1hr", tr`缓存写入（1 小时）`],
] as const;
export type Rate = (typeof RATES)[number][0];
const rated = <T>(of: (rate: Rate) => T) =>
  Object.fromEntries(RATES.map(([rate]) => [rate, of(rate)])) as Record<
    Rate,
    T
  >;

/** A decimal number with its point moved, digit by digit: 3 is 0.000003 by -6. */
function shiftDecimal(raw: unknown, shift: number): string | null {
  if (raw == null) return null;
  const match = /^(\d+)(?:\.(\d*))?(?:[eE]([+-]?\d+))?$/.exec(
    String(raw).trim(),
  );
  if (!match) return null;
  const [, whole, part = "", power] = match;
  const digits = (whole + part).replace(/^0+/, "");
  if (!digits) return "0";
  const zeros = Number(power ?? 0) - part.length + shift;
  if (!Number.isSafeInteger(zeros) || Math.abs(zeros) > 100) return null;
  if (zeros >= 0) return digits + "0".repeat(zeros);
  const text = digits.padStart(1 - zeros, "0");
  const fraction = text.slice(zeros).replace(/0+$/, "");
  return text.slice(0, zeros) + (fraction && `.${fraction}`);
}

/** What a million tokens cost at a rate, as it is read. */
export function perMillion(rate: unknown): string {
  const text = shiftDecimal(rate, 6);
  return text === null
    ? "—"
    : Number(text).toLocaleString(localeTag(), { maximumFractionDigits: 8 });
}

/**
 * What the form has a field for: dollars for a million tokens, those of a
 * longer context, and how many times as much a faster answer costs.
 */
export type PriceForm = {
  rates: Record<Rate, string>;
  /** In thousands of tokens. Empty where one price goes for every length. */
  threshold: string;
  long: Record<Rate, string>;
  /** Empty where it is the usual one, or the card has rates for it. */
  fast: string;
};

const THRESHOLD = "long_context_input_token_threshold";
const priority = /_(priority|fast)$/;

/** The lengths of context from which the card has other rates, in thousands. */
const bandsOf = (card: Card) =>
  Object.keys(card)
    .flatMap((key) => {
      const band = /^(.+)_above_(\d+)k_tokens$/.exec(key);
      return band && RATES.some(([rate]) => rate === band[1])
        ? [Number(band[2])]
        : [];
    })
    .sort((a, b) => a - b);

export function formOf(card: Card): PriceForm {
  const million = (value: unknown) => shiftDecimal(value, 6) ?? "";
  const rates = rated((rate) => million(card[rate]));
  const fast = String(card.fast_multiplier ?? "");
  const [band] = bandsOf(card);
  if (band !== undefined)
    return {
      rates,
      fast,
      threshold: String(band),
      long: rated((rate) => million(card[`${rate}_above_${band}k_tokens`])),
    };
  // Written as so many times the usual rate, for what goes in and comes out.
  const from = Number(card[THRESHOLD] ?? 0);
  if (!from || from % 1000)
    return { rates, fast, threshold: "", long: rated(() => "") };
  const longer = (rate: Rate) => {
    const times = Number(
      card[
        rate === "output_cost_per_token"
          ? "long_context_output_cost_multiplier"
          : "long_context_input_cost_multiplier"
      ] ?? 1,
    );
    return rates[rate] && String(Number((Number(rates[rate]) * times).toFixed(8)));
  };
  return { rates, fast, threshold: String(from / 1000), long: rated(longer) };
}

/** The card with what was changed on its form, and all else as it was. */
export function cardWith(card: Card, form: PriceForm): Card {
  const was = formOf(card);
  const next = { ...card };
  const set = (key: string, millions: string) => {
    const rate = shiftDecimal(millions, -6);
    if (rate === null) delete next[key];
    else next[key] = rate;
  };
  for (const [rate] of RATES)
    if (form.rates[rate] !== was.rates[rate]) set(rate, form.rates[rate]);
  if (
    form.threshold !== was.threshold ||
    RATES.some(([rate]) => form.long[rate] !== was.long[rate])
  ) {
    for (const key of Object.keys(next))
      if (key.startsWith("long_context_")) delete next[key];
    for (const [rate] of RATES) {
      delete next[`${rate}_above_${was.threshold}k_tokens`];
      if (Number(form.threshold))
        set(`${rate}_above_${Number(form.threshold)}k_tokens`, form.long[rate]);
    }
  }
  if (form.fast !== was.fast) {
    // One number takes the place of rates of its own, which it would leave.
    for (const key of Object.keys(next))
      if (priority.test(key)) delete next[key];
    if (form.fast) next.fast_multiplier = form.fast;
    else delete next.fast_multiplier;
  }
  return next;
}

/** What is wrong with a form, if anything is. */
export function formFault(form: PriceForm): string | null {
  const numbers = [
    ...Object.values(form.rates),
    ...(form.threshold ? Object.values(form.long) : []),
    form.fast,
  ];
  if (numbers.some((text) => text && !/^\d+(\.\d+)?$/.test(text)))
    return tr`单价和倍数必须为非负数`;
  if (form.threshold && !/^[1-9]\d*$/.test(form.threshold))
    return tr`长上下文门槛必须为正整数`;
  return null;
}

/** What else a card has prices for, beside the usual ones: what and how much. */
export function extrasOf(card: Card): { long?: string; fast?: string } {
  const form = formOf(card);
  const own = Object.keys(card).some((key) => priority.test(key));
  // Each source has its own word for a faster answer.
  const at = (rate: Rate) =>
    perMillion(card[`${rate}_priority`] ?? card[`${rate}_fast`]);
  return {
    long:
      form.threshold &&
      tr`上下文超过 ${form.threshold}K：输入 $${form.long.input_cost_per_token || form.rates.input_cost_per_token}，输出 $${form.long.output_cost_per_token || form.rates.output_cost_per_token}`,
    fast: form.fast
      ? tr`fast 与 priority 按 ${form.fast} 倍计价`
      : own
        ? tr`fast 与 priority：输入 $${at("input_cost_per_token")}，输出 $${at("output_cost_per_token")}`
        : undefined,
  };
}
