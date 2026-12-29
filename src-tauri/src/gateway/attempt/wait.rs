//! Waiting for a provider to have capacity again. The trail changes before
//! the wait and after it, never during it, so that a transport may drop the
//! wait at any moment.
use super::{told_seconds, Trail};
use crate::{
    events::Record,
    gateway::{
        admission::{CapacitySource, Rejected},
        failover::{Failure, WaitKind},
        model::Settings,
        routing::{self, Requirement},
        wait_budget::WaitBudget,
        Gateway, Route,
    },
};
use std::time::Duration;

pub(in crate::gateway) fn capacity_delay(
    settings: &Settings,
    retry_after: Option<Duration>,
) -> Duration {
    retry_after.unwrap_or(Duration::from_secs(settings.capacity_retry_seconds))
}

pub(in crate::gateway) struct Wait {
    pub sources: Vec<CapacitySource>,
    pub delay: Duration,
    /// Whether it is for the provider the conversation is at.
    pub owner: bool,
    /// The provider whose quota is asked after meanwhile, and the refusal
    /// that is asked for.
    pub route: Option<Route>,
    pub cause: Option<Record>,
}
impl Wait {
    /// The wait for `route` while a capacity limit rests it, where it is the
    /// provider the conversation was established at.
    pub fn for_owner(
        gateway: &Gateway,
        route: &Route,
        established: Option<&str>,
        requirement: &Requirement,
        model: Option<&str>,
    ) -> Option<Self> {
        // The reset generation is read first: a reset between the two is one
        // the wait hears of.
        let source = gateway.0.admission.capacity_source(&route.provider.id);
        let health = route.health_for(requirement);
        let seconds = routing::owner_wait(established, &route.provider.id, &health)?;
        Some(Self {
            sources: vec![source],
            delay: Duration::from_secs(seconds),
            owner: true,
            route: Some(route.clone()),
            cause: gateway.capacity_cause(&route.provider.id, model, &health),
        })
    }
    /// Says whether the provider turned out to have no quota left, which
    /// waiting longer does not cure (`Trail::spent`). `budget` shows it as a
    /// wait for capacity, and once it is over as one to be admitted again.
    pub async fn run(
        &self,
        gateway: &Gateway,
        max_waiting: usize,
        budget: &WaitBudget,
    ) -> Result<bool, Rejected> {
        let provider = self.route.as_ref().map(|route| route.provider.id.as_str());
        budget.describe(provider, None, "capacity");
        let spent = gateway
            .wait_capacity_checked(
                &self.sources,
                self.delay,
                max_waiting,
                self.owner,
                self.route.as_ref(),
                self.cause.as_ref(),
            )
            .await;
        budget.describe(provider, None, "admission");
        spent
    }
}
impl Trail {
    /// The wait for the providers that had no capacity for the request.
    pub fn await_capacity(&mut self, settings: &Settings) -> Wait {
        let delay = capacity_delay(settings, self.capacity.retry_after);
        self.failover.wait(
            if self.capacity.retry_after.is_some() {
                WaitKind::RetryAfter
            } else {
                WaitKind::CapacityRetry
            },
            Some(told_seconds(delay)),
        );
        let route = self
            .capacity
            .owner
            .as_deref()
            .or_else(|| {
                self.last_error
                    .as_ref()
                    .and_then(|e| e.provider_id.as_deref())
            })
            .and_then(|id| self.routes.get(id))
            .cloned();
        Wait {
            sources: self.capacity.sources.clone(),
            delay,
            owner: self.capacity.owner.is_some(),
            route,
            cause: self.last_error.as_deref().cloned(),
        }
    }
    /// The wait of a request that came while the provider its conversation is
    /// at, the only one it may go to, was resting: it waits as the one that
    /// met the limit does.
    pub fn await_owner(
        &mut self,
        gateway: &Gateway,
        candidates: &[Route],
        established: Option<&str>,
        requirement: &Requirement,
        model: Option<&str>,
    ) -> Option<Wait> {
        let [route] = candidates else { return None };
        if self.attempted > 0 {
            return None;
        }
        let wait = Wait::for_owner(gateway, route, established, requirement, model)?;
        self.budget.protect_capacity();
        self.failover
            .wait(WaitKind::CapacityRetry, Some(told_seconds(wait.delay)));
        Some(wait)
    }
    /// The provider waited for has no quota left. The request is another's.
    pub fn spent(&mut self, wait: &Wait) {
        if let Some(route) = &wait.route {
            self.turned_away(&route.provider);
        }
        self.capacity.owner = None;
        self.failover.failure(Failure::AccountRejected);
    }
    /// The wait is over and the queue was read again: the provider the
    /// conversation is at has the next attempt, while it is still there.
    pub fn resume(&mut self) {
        self.retry_owner = self
            .capacity
            .owner
            .take()
            .filter(|owner| self.ids.contains(owner));
        self.capacity.clear();
    }
}
