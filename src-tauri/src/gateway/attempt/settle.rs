//! What a failed attempt leaves the trail with. What the failure is, and what
//! it says of the provider's health, each transport reads in its own answer.
use super::{told_seconds, Trail};
use crate::{
    events::{Action, Record},
    gateway::{
        admission::CapacitySource, compaction::Lease, health_settlement, protocol::Protocol,
        routing::Requirement, Gateway, Route,
    },
};
use std::time::Duration;

/// What follows a refusal, as its event tells: the request stays at the
/// provider, goes to the next one, or, where nothing but capacity was wanting,
/// waits for some.
pub(in crate::gateway) fn follows(stays: bool, next: bool, capacity: bool) -> Action {
    if stays {
        Action::RetryingSame
    } else if next {
        Action::TryingNext
    } else if capacity {
        Action::Waiting
    } else {
        Action::Returned
    }
}
impl Trail {
    /// The provider had no capacity for the request: the attempt does not
    /// count, and the time a queue is waited in does not hold from here on.
    pub fn uncount(&mut self) {
        self.ordinary_attempts = self.ordinary_attempts.saturating_sub(1);
        self.capacity.protected = true;
        self.budget.protect_capacity();
    }
    /// `route` is waited for once no other provider is left. Where the
    /// conversation is there (`owner`), no other is asked meanwhile.
    pub fn wait_for(
        &mut self,
        route: &Route,
        reset_generation: u64,
        requirement: &Requirement,
        retry_after: Option<Duration>,
        owner: bool,
    ) {
        if owner {
            self.capacity.owner = Some(route.provider.id.clone());
            self.ids.clear();
        }
        self.capacity.pending = true;
        self.capacity.sources.push(CapacitySource {
            provider_id: route.provider.id.clone(),
            reset_generation,
        });
        let rest = Duration::from_secs(route.health_for(requirement).retry_in);
        self.capacity.retry_after = self.capacity.retry_after.max(retry_after).max(Some(rest));
    }
    /// Reports the failure `event` was made of, once its slot is settled.
    /// `again` is how long the request then waits to ask the provider again,
    /// where it does.
    pub fn report(
        &mut self,
        gateway: &Gateway,
        protocol: &Protocol,
        mut event: Record,
        again: Option<Duration>,
    ) {
        if let Some(delay) = again {
            event.action = Action::RetryingSame;
            event.details.wait_seconds = Some(told_seconds(delay));
        }
        self.last_error = Some(self.failover.report_failure(Some(protocol), || {
            health_settlement::publish(gateway, event)
        }));
    }
    /// The provider a compacted conversation was handed to cannot read it:
    /// its owner has the next attempt, while it is still in the queue. Says
    /// whether it is.
    pub fn return_to_owner(&mut self, lease: Option<&Lease>) -> bool {
        let owner = lease
            .filter(|lease| lease.handoff)
            .and_then(|lease| lease.owner.as_ref())
            .filter(|owner| self.ids.contains(owner));
        if let Some(owner) = owner {
            self.retry_owner = Some(owner.clone());
        }
        owner.is_some()
    }
}
