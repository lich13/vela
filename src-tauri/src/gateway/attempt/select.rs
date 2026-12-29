//! Which of the providers left in its queue the next attempt may go to.
use super::Trail;
use crate::gateway::{
    ability::Needs,
    compaction::{unidentified_candidates, Intake, Lease},
    failover::Stage,
    routing::Requirement,
    Gateway, Route,
};

/// What a request asks of the provider it goes to, and what it is bound to.
pub(in crate::gateway) struct Terms<'a> {
    pub path: &'a str,
    pub requirement: &'a Requirement,
    pub needs: Needs,
    /// The only provider it may go to.
    pub pinned: Option<&'a str>,
    /// It goes on with a response no provider is known to have given.
    pub unknown_affinity: bool,
    pub ownership: Option<&'a Lease>,
    /// It belongs to no conversation that is known, where each stays with a
    /// provider: the ones that ask for new or compacted conversations alone
    /// are not for it.
    pub unidentified: bool,
}
pub(in crate::gateway) struct Selection {
    pub candidates: Vec<Route>,
    /// Whether a provider left in the queue serves the model.
    pub serves_model: bool,
    /// Whether a provider that takes new threads was passed over for not
    /// serving the model.
    pub new_thread_denied: bool,
}
impl Selection {
    /// The model is served, though by no provider the request may go to.
    pub fn refused(&self, terms: &Terms<'_>) -> bool {
        self.serves_model && !self.candidates.iter().any(|r| terms.serves(r))
    }
}
impl Terms<'_> {
    fn serves(&self, route: &Route) -> bool {
        self.requirement
            .allows(route.provider.allowed_models.as_deref())
    }
}
impl Trail {
    /// Whether a provider failed the request, or is known to have no quota
    /// for it: the policy of a conversation's first choice is over.
    fn failed(&self) -> bool {
        self.attempted > 0 || !self.hard_denied.is_empty()
    }
    /// The providers left in the queue that can serve the request at all.
    pub fn able(&self, gateway: &Gateway, terms: &Terms<'_>) -> Vec<Route> {
        self.ids
            .iter()
            .filter_map(|id| self.routes.get(id))
            .filter(|r| r.accepts_protocol(terms.path) && gateway.admits(r, terms.needs))
            .cloned()
            .collect()
    }
    /// Those of them the next attempt may go to: the ones that serve the
    /// model, when any does, narrowed to the provider it goes back to or to
    /// what the thread policy leaves the conversation.
    pub fn select(&mut self, mut candidates: Vec<Route>, terms: &Terms<'_>) -> Selection {
        let serves_model = candidates.iter().any(|r| terms.serves(r));
        let new_thread_denied = terms
            .ownership
            .is_some_and(|lease| lease.admission_policy().0 == Intake::NewThread)
            && candidates
                .iter()
                .any(|r| r.provider.take_new_threads && !terms.serves(r));
        if serves_model {
            candidates.retain(|r| terms.serves(r));
        }
        self.budget.capacity_owner = None;
        if let Some(owner) = self.retry_owner.take() {
            candidates.retain(|route| route.provider.id == owner);
        } else if let Some(lease) = terms.ownership.filter(|_| terms.pinned.is_none()) {
            candidates = if self.failed() {
                lease.candidates_after_failure(candidates, terms.requirement)
            } else {
                lease.candidates_for_admission(candidates, terms.requirement, &mut self.budget)
            };
        } else if terms.unidentified {
            candidates = unidentified_candidates(candidates);
        }
        Selection {
            candidates,
            serves_model,
            new_thread_denied,
        }
    }
    pub fn stage(&self, terms: &Terms<'_>) -> Stage {
        if terms.unknown_affinity {
            Stage::UnknownOwner
        } else if terms.pinned.is_some() {
            Stage::CursorPinned
        } else if self.failed() {
            Stage::FailureFallback
        } else if terms.ownership.is_some_and(|lease| lease.handoff) {
            Stage::ProactiveHandoff
        } else {
            Stage::Initial
        }
    }
    /// Has the admission check the thread policy again as it gives a slot.
    pub fn hold_to_policy(&mut self, terms: &Terms<'_>) {
        if terms.pinned.is_none() && (terms.ownership.is_some() || terms.unidentified) {
            let (intake, owner) = terms
                .ownership
                .map_or((Intake::Ordinary, None), Lease::admission_policy);
            self.budget.set_intake(intake, owner);
        }
        if self.failed() {
            // Its proactive priority gate must yield to the failure queue,
            // without dropping the claim.
            self.budget.handoff_owner = None;
        }
    }
}
