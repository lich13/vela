//! What a provider charges for the tools it runs itself inside a model's
//! response, on top of the response's tokens, and the one rule an attempt is
//! priced by wherever it is priced: as it ends, later where it ended without
//! a price, and when a gateway record is merged with a session's.
use super::{
    model::{decimal, Attempt, Evidence, Operation, PriceSnapshot, ToolUse},
    pricing::Quote,
};
use rust_decimal::Decimal;
use serde_json::{json, Value};

/// Whose prices the tools of a response are charged at. A relay is taken to
/// charge what the vendor whose protocol it speaks does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Vendor {
    Anthropic,
    OpenAi,
    Xai,
    /// Gemini 3 and later, which charge each query a grounded answer ran.
    Gemini,
    /// Gemini 2.5 and earlier, which charge a grounded request once.
    GeminiLegacy,
    /// DeepSeek, whose search and fetch within a conversation are free
    /// since 2026-11-18.
    DeepSeek,
}

/// What one use of each tool costs in US dollars, before the cost
/// multiplier, at each vendor. A tool a vendor runs whose cost its response
/// does not tell has no row and is counted, not priced: Anthropic's code
/// execution, charged by the hour of its container. DeepSeek has no rows:
/// whatever it counts is free.
const RATES: &[(Vendor, &str, &str)] = &[
    (Vendor::Anthropic, "web_search", "0.01"),
    (Vendor::Anthropic, "web_fetch", "0"),
    (Vendor::OpenAi, "web_search", "0.01"),
    (Vendor::Xai, "web_search", "0.005"),
    (Vendor::Xai, "code_execution", "0.005"),
    // A search of X is charged by the posts and the users it fetched, not
    // by the call.
    (Vendor::Xai, "x_search", "0"),
    (Vendor::Xai, "x_posts", "0.005"),
    (Vendor::Xai, "x_users", "0.01"),
    (Vendor::Gemini, "grounding_queries", "0.014"),
    // A grounded request of Gemini 2.5 or earlier is charged once, however
    // many queries it ran.
    (Vendor::GeminiLegacy, "grounding_queries", "0"),
    (Vendor::GeminiLegacy, "grounded_request", "0.035"),
];

impl Vendor {
    fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Xai => "xai",
            Self::Gemini => "gemini",
            Self::GeminiLegacy => "gemini_legacy",
            Self::DeepSeek => "deepseek",
        }
    }
    /// The vendor of the tools the response of `a`, an attempt of a request
    /// of `client`'s, ran. Each client but pi speaks its vendor's protocol;
    /// pi speaks each, and what its response counted, or else the family of
    /// its model, tells whose tools ran. A DeepSeek model runs DeepSeek's
    /// tools whichever protocol asked for them.
    pub(crate) fn of(a: &Attempt, client: &str, t: &ToolUse) -> Self {
        let models = [
            a.response_model.as_deref(),
            a.upstream_model.as_deref(),
            a.pricing_model.as_deref(),
        ];
        let family = |prefix: &str| {
            models
                .into_iter()
                .flatten()
                .any(|m| base(m).starts_with(prefix))
        };
        if client == "dsh" || family("deepseek") {
            return Self::DeepSeek;
        }
        let gemini = || {
            let model = a
                .pricing_model
                .as_deref()
                .or(a.response_model.as_deref())
                .or(a.upstream_model.as_deref());
            if model.and_then(generation).is_some_and(|n| n < 3) {
                Self::GeminiLegacy
            } else {
                Self::Gemini
            }
        };
        match client {
            "claude" => Self::Anthropic,
            "codex" => Self::OpenAi,
            "grok" => Self::Xai,
            "antigravity" => gemini(),
            _ if t.x_search > 0
                || t.x_posts > 0
                || t.x_users > 0
                || t.upstream_cost_usd.is_some()
                || family("grok") =>
            {
                Self::Xai
            }
            _ if t.grounding_queries > 0 || t.tool_prompt_tokens.is_some() || family("gemini") => {
                gemini()
            }
            _ if family("claude") => Self::Anthropic,
            _ => Self::OpenAi,
        }
    }
    /// What one use of `tool` costs at this vendor: `None` where it is
    /// counted and not priced.
    fn rate(self, tool: &str) -> Option<Decimal> {
        if self == Self::DeepSeek {
            return Some(Decimal::ZERO);
        }
        RATES
            .iter()
            .find(|(vendor, name, _)| *vendor == self && *name == tool)
            .and_then(|(_, _, rate)| decimal(rate))
    }
}

/// A model's name as its vendor knows it: lowercase, without the path or
/// the vendor before it.
fn base(model: &str) -> String {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
}

/// The generation of a Gemini model by its name: 2 of `gemini-2.5-flash`, 3
/// of `gemini-3.1-pro-preview`, none of a name without one.
fn generation(model: &str) -> Option<u32> {
    let name = base(model);
    let rest = name.strip_prefix("gemini-")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Each tool `t` counts, how often, and what one use of it costs at
/// `vendor`.
fn items(vendor: Vendor, t: &ToolUse) -> Vec<(&'static str, u32, Option<Decimal>)> {
    let grounded = u32::from(vendor == Vendor::GeminiLegacy && t.grounding_queries > 0);
    [
        ("web_search", t.web_search),
        ("x_search", t.x_search),
        ("x_posts", t.x_posts),
        ("x_users", t.x_users),
        ("web_fetch", t.web_fetch),
        ("code_execution", t.code_execution),
        ("grounding_queries", t.grounding_queries),
        ("grounded_request", grounded),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(tool, count)| (tool, count, vendor.rate(tool)))
    .collect()
}

/// Adds to the price of a model's tokens what the tools its response ran
/// cost at `vendor`, times the price's multiplier: each priced tool's rate
/// joins the rates as `tool_<name>`, and the basis keeps under `tool_fees`
/// the vendor, each tool's count and rate, and what they added.
fn add_fees(price: &mut PriceSnapshot, vendor: Vendor, t: &ToolUse) -> Option<()> {
    let items = items(vendor, t);
    if items.is_empty() && t.tool_prompt_tokens.is_none() {
        return Some(());
    }
    let mut fee = Decimal::ZERO;
    for (tool, count, rate) in &items {
        if let Some(rate) = rate {
            fee = fee.checked_add(rate.checked_mul(Decimal::from(*count))?)?;
            price
                .rates
                .insert(format!("tool_{tool}"), rate.normalize().to_string());
        }
    }
    let fee = fee.checked_mul(decimal(&price.multiplier)?)?.normalize();
    price.cost = decimal(&price.cost)?
        .checked_add(fee)?
        .normalize()
        .to_string();
    let mut fees = json!({
        "vendor": vendor.as_str(),
        "items": items
            .iter()
            .map(|(tool, count, rate)| {
                json!({"tool": tool, "count": count, "rate": rate.map(|r| r.normalize().to_string())})
            })
            .collect::<Vec<_>>(),
        "cost": fee.to_string(),
    });
    if let Some(tokens) = t.tool_prompt_tokens {
        fees["tool_prompt_tokens"] = json!(tokens);
    }
    if t.evidence == Evidence::Partial {
        fees["evidence"] = json!("partial");
    }
    match &mut price.basis {
        Some(Value::Object(basis)) => {
            basis.insert("tool_fees".into(), fees);
        }
        basis => *basis = Some(json!({ "tool_fees": fees })),
    }
    Some(())
}

impl Attempt {
    /// What the attempt costs, by the one rule each pricing of it follows:
    /// as it ends, later where it ended without a price, and when a gateway
    /// record is merged with a session's. `quote` holds the prices of the
    /// tokens of its model; `client` is the request's.
    ///
    /// An attempt an account of a subscription served costs nothing. A
    /// tool's request is charged by the request. A model's response that
    /// says what it cost (xAI's `cost_in_usd_ticks`) costs that, times the
    /// multiplier, tokens and tools and all. Any other is charged its
    /// tokens, the prompt of its tools' results (Gemini's
    /// `toolUsePromptTokenCount`) as input among them, and then what the
    /// tools its provider ran cost. An attempt whose tokens cannot be priced
    /// has no price, whatever its tools cost.
    pub fn charge(&self, quote: Option<&Quote>, client: &str) -> Option<PriceSnapshot> {
        if self.subscription {
            return Some(self.subscription_price());
        }
        if self.operation.tool() {
            return self.request_price(client);
        }
        let tools = self
            .tool_use
            .as_ref()
            .filter(|_| self.operation == Operation::Model);
        if let Some(cost) = tools.and_then(|t| t.upstream_cost_usd) {
            return self.upstream_price(cost);
        }
        let mut tokens = self.tokens.clone();
        if let Some(extra) = tools.and_then(|t| t.tool_prompt_tokens) {
            tokens.input = tokens.input.map(|n| n.saturating_add(extra));
            tokens.inclusive_input = tokens.inclusive_input.map(|n| n.saturating_add(extra));
        }
        let mut price = quote?.calculate(&tokens, self.price_tier())?;
        if let Some(t) = tools {
            add_fees(&mut price, Vendor::of(self, client, t), t)?;
        }
        Some(price)
    }
    /// The price of an attempt a subscription served: nothing, marked as
    /// such.
    fn subscription_price(&self) -> PriceSnapshot {
        PriceSnapshot {
            version: "subscription-v1".into(),
            source: "subscription".into(),
            model: self.grouping_model().unwrap_or_default().into(),
            multiplier: self.cost_multiplier.clone(),
            rates: Default::default(),
            cost: "0".into(),
            basis: Some(json!({"subscription": true})),
        }
    }
    /// The price of an attempt whose response said what it cost, `cost` US
    /// dollars.
    fn upstream_price(&self, cost: Decimal) -> Option<PriceSnapshot> {
        let multiplier = decimal(&self.cost_multiplier)?;
        Some(PriceSnapshot {
            version: "upstream-cost-v1".into(),
            source: "upstream".into(),
            model: self.pricing_model.clone().unwrap_or_default(),
            multiplier: self.cost_multiplier.clone(),
            rates: Default::default(),
            cost: cost.checked_mul(multiplier)?.normalize().to_string(),
            basis: Some(json!({
                "upstream_cost_usd": cost.normalize().to_string(),
                "reported_as": "cost_in_usd_ticks",
            })),
        })
    }
}

#[cfg(test)]
#[path = "tool_fees_tests.rs"]
mod tests;
