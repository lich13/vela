//! What has no price, and pricing history anew with the prices of today.
use super::{
    model::{decimal, failure, now, Attempt, Filter, Tokens, UNKNOWN_MODEL},
    pricing, query,
    store::{db, Job, Store, BATCH},
    Service,
};
use crate::storage::{self, Result};
use rusqlite::Connection;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long a round of pricing history anew goes on between two reports of
/// how far it is.
const REPORT: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpricedModel {
    pub model: String,
    pub clients: Vec<String>,
    pub requests: u64,
    pub tokens: Tokens,
    pub last_at: i64,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unpriced {
    /// Requests, each counted once whatever number of its attempts has no price.
    pub requests: u64,
    pub models: Vec<UnpricedModel>,
}
/// What `f` counts that has nothing to price it by, the most requests first.
pub(super) fn unpriced(c: &Connection, f: &Filter) -> Result<Unpriced> {
    let (cte, args) = query::selection(f);
    let sql = format!(
        "{}, panels(panel) AS (VALUES('totals'),('model'))
        SELECT CASE panel WHEN 'model' THEN coalesce(model,'{UNKNOWN_MODEL}') END model,group_concat(DISTINCT usage_label(client)),max(time),{}
        FROM panels CROSS JOIN m WHERE {} AND source<>'grok' GROUP BY 1",
        cte.replace("m AS (", "m AS MATERIALIZED ("),
        query::sums(f),
        query::unpriced("m", "m.model")
    );
    let mut statement = db(c.prepare(&sql))?;
    let rows = db(
        statement.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                query::totals(r, 3)?,
            ))
        }),
    )?;
    let mut found = Unpriced::default();
    for row in rows {
        let (model, clients, last_at, totals) = db(row)?;
        let Some(model) = model else {
            found.requests = totals.unpriced;
            continue;
        };
        let mut clients: Vec<_> = clients.split(',').map(str::to_owned).collect();
        clients.sort();
        found.models.push(UnpricedModel {
            model,
            clients,
            requests: totals.unpriced,
            tokens: totals.tokens,
            last_at,
        });
    }
    found
        .models
        .sort_by(|a, b| (b.requests, &a.model).cmp(&(a.requests, &b.model)));
    Ok(found)
}
/// Which history, and by which prices.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Scope {
    /// Settings that are not saved yet: tried only, never written with.
    pub config: Option<pricing::Config>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub client: Option<String>,
    pub models: Option<Vec<String>>,
    /// Only what has no price yet.
    pub unpriced: bool,
}
impl Scope {
    /// What a query of its records is asked, `linked` as in `Filter`.
    pub(super) fn filter(&self, linked: Option<String>) -> Filter {
        Filter {
            start: self.start,
            end: self.end,
            client: self.client.clone(),
            linked,
            ..Filter::default()
        }
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepricedModel {
    pub model: String,
    pub requests: u64,
    pub before: String,
    pub after: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// What `reprice_usage` is asked with; none where unsaved settings were tried.
    pub token: Option<String>,
    /// Requests whose cost would change.
    pub requests: u64,
    pub before: String,
    pub after: String,
    /// Requests kept only as a day's sum, which stay as they are.
    pub archived: u64,
    pub models: Vec<RepricedModel>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
}
/// What the requests priced anew cost before, and what they do now.
#[derive(Default)]
pub(super) struct Tally {
    all: Cost,
    models: BTreeMap<String, Cost>,
}
#[derive(Default)]
struct Cost {
    requests: u64,
    before: Decimal,
    after: Decimal,
}
impl Tally {
    /// Counts one request, by the attempts of it that cost something else.
    pub(super) fn add(&mut self, before: &[Attempt], after: &[Attempt]) {
        let cost = |a: &Attempt| a.price.as_ref().and_then(|p| decimal(&p.cost));
        let mut models = BTreeSet::new();
        for (old, new) in before.iter().zip(after) {
            let (old, new, model) = (cost(old), cost(new), new.grouping_model());
            if old == new {
                continue;
            }
            let model = model.unwrap_or(UNKNOWN_MODEL);
            let of = self.models.entry(model.to_owned()).or_default();
            of.requests += u64::from(models.insert(model.to_owned()));
            for sum in [&mut self.all, of] {
                sum.before += old.unwrap_or_default();
                sum.after += new.unwrap_or_default();
            }
        }
        self.all.requests += u64::from(!models.is_empty());
    }
    fn preview(self, token: Option<String>, archived: u64) -> Preview {
        let text = |cost: Decimal| cost.normalize().to_string();
        let mut models: Vec<_> = self
            .models
            .into_iter()
            .map(|(model, cost)| {
                (
                    (cost.after - cost.before).abs(),
                    RepricedModel {
                        model,
                        requests: cost.requests,
                        before: text(cost.before),
                        after: text(cost.after),
                    },
                )
            })
            .collect();
        models.sort_by(|a, b| (b.0, &a.1.model).cmp(&(a.0, &b.1.model)));
        Preview {
            token,
            requests: self.all.requests,
            before: text(self.all.before),
            after: text(self.all.after),
            archived,
            models: models.into_iter().map(|(_, model)| model).collect(),
        }
    }
}
/// What was last tried, and by which prices: the one thing `reprice` does.
pub(super) struct Offer {
    token: String,
    scope: Scope,
    prices: String,
}
impl Service {
    /// What prices are told apart by: the prices, and the model a request is
    /// priced as.
    fn price_stamp(prices: &pricing::Pricing, preference: &str) -> String {
        format!("{}:{preference}", prices.stamp())
    }
    /// What pricing `scope` anew would come to. Writes nothing.
    pub fn preview_reprice(&self, mut scope: Scope) -> Result<Preview> {
        // What comes in from now on has the prices of now already.
        scope.end = Some(scope.end.unwrap_or(i64::MAX).min(now()));
        let trying = scope.config.take();
        let tried = trying.is_some();
        let prices = match trying {
            Some(config) => self.prices()?.trying(config)?,
            None => self.prices()?.frozen(),
        };
        let preference = self.settings().pricing_model;
        let stamp = Self::price_stamp(&prices, &preference);
        let job = Job {
            pricing: &prices,
            preference: &preference,
            scope: Some(&scope),
        };
        let (tally, archived) = self.read(|store| {
            let mut tally = Tally::default();
            for rids in store.records_to_price(&job)?.chunks(BATCH) {
                store.try_prices(&job, rids, &mut tally)?;
            }
            Ok((tally, store.summed_up(&job)?))
        })?;
        let token = (!tried).then(|| {
            let asked = serde_json::to_string(&(&scope, &stamp)).unwrap_or_default();
            storage::digest(asked.as_bytes())
        });
        *self.0.offer.lock() = token.clone().map(|token| Offer {
            token,
            scope,
            prices: stamp,
        });
        Ok(tally.preview(token, archived))
    }
    /// Prices anew what `token` was given for, on a thread of its own, and
    /// calls `report` when there is something new to tell of it
    /// (`pricing::View::reprice`): as it begins, now and then, and with `true`
    /// at its end.
    pub fn reprice(&self, token: &str, report: impl Fn(bool) + Send + 'static) -> Result<()> {
        let prices = self.prices()?.frozen();
        // Held on to as the prices are: what is set from now on is not what
        // was tried.
        let preference = self.settings().pricing_model;
        let scope = {
            let offer = self.0.offer.lock();
            let offer = offer
                .as_ref()
                .filter(|o| o.token == token && o.prices == Self::price_stamp(&prices, &preference))
                .ok_or_else(|| failure("价格、设置或重算范围已变化，请重新试算"))?;
            offer.scope.clone()
        };
        if self.0.repricing.swap(true, Ordering::AcqRel) {
            return Err(failure("正在重算历史费用，请等它完成"));
        }
        prices.told(Progress::default());
        report(false);
        let service = self.clone();
        std::thread::spawn(move || {
            let mut progress = Progress::default();
            let result =
                service.price_history(&prices, &preference, &scope, &mut progress, &report);
            match result {
                Ok(()) => *service.0.offer.lock() = None,
                Err(error) => progress.error = Some(error.message),
            }
            progress.finished_at = Some(now());
            prices.told(progress);
            service.0.repricing.store(false, Ordering::Release);
            let _ = service.0.events.send(());
            report(true);
        });
        Ok(())
    }
    fn price_history(
        &self,
        prices: &pricing::Pricing,
        preference: &str,
        scope: &Scope,
        progress: &mut Progress,
        report: &impl Fn(bool),
    ) -> Result<()> {
        let _guard = self.0.backfill_lock.lock();
        let job = Job {
            pricing: prices,
            preference,
            scope: Some(scope),
        };
        let rids = self.read(|store| store.records_to_price(&job))?;
        progress.total = rids.len() as u64;
        let mut reported: Option<Instant> = None;
        for batch in rids.chunks(BATCH) {
            if reported.is_none_or(|at| at.elapsed() >= REPORT) {
                reported = Some(Instant::now());
                prices.told(progress.clone());
                report(false);
            }
            self.query(|store: &mut Store| store.price_records(&job, batch))?;
            progress.done += batch.len() as u64;
        }
        Ok(())
    }
}
