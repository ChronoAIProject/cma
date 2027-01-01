//! Optional, process-local evidence; never a receiving lease or permission to act.
use std::collections::BTreeMap;
use std::sync::Mutex;

use super::{decision_rules, OwnershipFailure, TransportOwner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OwnershipReceiver {
    runtime_id: String,
    pod_uid: String,
    container_id: String,
    restart_count: i32,
}

impl OwnershipReceiver {
    // Rule — Borrow the full original runtime identifier.
    #[cfg_attr(verus_keep_ghost, verus_spec(value =>
        ensures ownership_receiver_runtime_id_rule(self, value),
    ))]
    pub fn runtime_id(&self) -> &str {
        self.runtime_id.as_str()
    }

    // formal: core — Project the exact runtime, Pod and container IDs and observed restart count. | Native binding | Missing observations produce no incarnation. The same byte and restart bounds govern capture and use. | owner_protocol::evidence::capture_receiver
    pub fn from_native(
        handle: &cma_runtime_wire::runtime::RuntimeHandle,
        binding: &crate::agent_sandbox::model_pod_binding::PodBinding,
    ) -> Option<Self> {
        capture_receiver(
            handle.as_str(),
            &binding.pod_uid,
            binding.runtime_container_id.as_deref(),
            binding.runtime_restart_count,
        )
    }
}

// Rule — Capture only a complete bounded incarnation and retain each original field.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ownership_receiver_capture(runtime, pod, container, restarts, result),
))]
pub fn capture_receiver(
    runtime: &str,
    pod: &str,
    container: Option<&str>,
    restarts: Option<i32>,
) -> Option<OwnershipReceiver> {
    let (runtime, pod, container, restarts) =
        decision_rules::native_receiver_key(runtime, pod, container, restarts)?;
    Some(OwnershipReceiver {
        runtime_id: runtime.to_owned(),
        pod_uid: pod.to_owned(),
        container_id: container.to_owned(),
        restart_count: restarts,
    })
}

// Rule — Use only the original complete, bounded receiver incarnation as the ownership evidence key.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ownership_receiver_admission(receiver, result),
))]
pub fn admitted_receiver(receiver: Option<&OwnershipReceiver>) -> Option<&OwnershipReceiver> {
    let receiver = receiver?;
    if decision_rules::native_receiver_key(
        receiver.runtime_id.as_str(),
        receiver.pod_uid.as_str(),
        Some(receiver.container_id.as_str()),
        Some(receiver.restart_count),
    )
    .is_some()
    {
        Some(receiver)
    } else {
        None
    }
}

// Rule — Preserve the original owned receiver exactly when eligible for evidence history.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ownership_owned_receiver_admission(receiver, result),
))]
pub fn admit_owned_receiver(receiver: Option<OwnershipReceiver>) -> Option<OwnershipReceiver> {
    if admitted_receiver(receiver.as_ref()).is_some() {
        receiver
    } else {
        None
    }
}

// Rule — Borrow the stored receiver when present and preserve absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures ownership_borrowed_receiver_rule(receiver, result),
))]
pub fn borrow_recorded_receiver(
    receiver: &Option<OwnershipReceiver>,
) -> Option<&OwnershipReceiver> {
    receiver.as_ref()
}

#[derive(Clone, Debug)]
pub struct FirstOwnershipFailure {
    owner: TransportOwner,
    receiver: Option<OwnershipReceiver>,
    failure: OwnershipFailure,
    confirmation_sent: bool,
    previously_confirmed: bool,
    challenge_valid: bool,
}

impl FirstOwnershipFailure {
    // formal: no decision — Borrow the original reported owner.
    pub fn owner(&self) -> &TransportOwner {
        &self.owner
    }
    // formal: core — Borrow the original optional receiver. | owner_protocol::evidence::borrow_recorded_receiver
    pub fn receiver(&self) -> Option<&OwnershipReceiver> {
        borrow_recorded_receiver(&self.receiver)
    }
    // formal: no decision — Copy the original typed failure observation.
    pub fn failure(&self) -> OwnershipFailure {
        self.failure
    }
    // formal: no decision — Read the original sent evidence.
    pub fn confirmation_sent(&self) -> bool {
        self.confirmation_sent
    }
    // formal: no decision — Read the original confirmation evidence.
    pub fn previously_confirmed(&self) -> bool {
        self.previously_confirmed
    }
    // formal: no decision — Read the original challenge evidence.
    pub fn challenge_valid(&self) -> bool {
        self.challenge_valid
    }
}

#[derive(Default)]
struct State {
    receivers: BTreeMap<OwnershipReceiver, (bool, bool)>,
    first: Option<FirstOwnershipFailure>,
    uncertain: bool,
    negotiations: usize,
}

/// Installed before the first receiver registration. Histories are bounded by
/// the authority's receiver limit, and confirmation state never moves backward.
#[derive(Default)]
pub struct OwnershipEvidence(Mutex<State>);

impl OwnershipEvidence {
    // formal: core — Consult the synchronized receiver state under its original mutex. | std::sync::Mutex and BTreeMap | The locked values are supplied to the production rule before publication. | owner_protocol::decision_rules::begin_negotiation
    pub fn negotiation(&self) -> Negotiation<'_> {
        let mut state = self.0.lock().unwrap();
        // Overlap can outlive a failure snapshot. Conservatively exclude the
        // whole attempt before either negotiation can send a confirmation.
        let (uncertain, next) =
            decision_rules::begin_negotiation(state.uncertain, state.negotiations);
        state.uncertain = uncertain;
        state.negotiations = next.unwrap_or_else(|| state.negotiations + 1);
        Negotiation { evidence: self }
    }

    // formal: core — Consult the synchronized receiver state under its original mutex. | std::sync::Mutex and BTreeMap | The locked values are supplied to the production rule before publication. | owner_protocol::decision_rules::failure_history_from_lookup
    pub fn first_failure(&self) -> Option<FirstOwnershipFailure> {
        let state = self.0.lock().unwrap();
        let mut first = state.first.clone()?;
        // Concurrent negotiations can confirm after the initiating rejection.
        // Keep its cause immutable, but consult all history at consumption time.
        let history = first
            .receiver
            .as_ref()
            .and_then(|receiver| state.receivers.get(receiver))
            .copied();
        (first.confirmation_sent, first.previously_confirmed) =
            decision_rules::failure_history_from_lookup(
                (first.confirmation_sent, first.previously_confirmed),
                history,
                state.uncertain,
            );
        Some(first)
    }

    // formal: core — Consult the synchronized receiver state under its original mutex. | std::sync::Mutex and BTreeMap | The locked values are supplied to the production rule before publication. | owner_protocol::decision_rules::confirmation_entry
    pub fn confirmation(&self, receiver: Option<&OwnershipReceiver>, succeeded: bool) {
        let mut state = self.0.lock().unwrap();
        let receiver = admitted_receiver(receiver);
        let history = receiver
            .and_then(|receiver| state.receivers.get(receiver))
            .copied();
        let Some((receiver, updated)) =
            decision_rules::confirmation_entry(receiver, state.receivers.len(), history, succeeded)
        else {
            state.uncertain = true;
            return;
        };
        *state.receivers.entry(receiver.clone()).or_default() = updated;
    }

    // formal: core — Retain the original first failure with no correlated receiver. | Mutex and ordered history boundary | Delegate once with no receiver or claim of a valid challenge. | owner_protocol::decision_rules::may_record_first
    pub fn record_unknown(&self, owner: TransportOwner, failure: OwnershipFailure) {
        self.record(owner, None, failure, false);
    }

    // formal: core — Consult the synchronized receiver state under its original mutex. | std::sync::Mutex and BTreeMap | The locked values are supplied to the production rule before publication. | owner_protocol::decision_rules::may_record_first
    pub fn record(
        &self,
        owner: TransportOwner,
        receiver: Option<OwnershipReceiver>,
        failure: OwnershipFailure,
        challenge_valid: bool,
    ) {
        let mut state = self.0.lock().unwrap();
        if !decision_rules::may_record_first(state.first.as_ref()) {
            return;
        }
        let receiver = admit_owned_receiver(receiver);
        let history = receiver
            .as_ref()
            .and_then(|receiver| state.receivers.get(receiver))
            .copied();
        let (confirmation_sent, previously_confirmed) =
            decision_rules::failure_history_from_lookup((false, false), history, state.uncertain);
        state.first = Some(FirstOwnershipFailure {
            owner,
            receiver,
            failure,
            confirmation_sent,
            previously_confirmed,
            challenge_valid,
        });
    }
}

pub struct Negotiation<'a> {
    evidence: &'a OwnershipEvidence,
}

impl Drop for Negotiation<'_> {
    // formal: core — Release one active negotiation under the original evidence lock. | Mutex boundary | Read the live counter and apply the checked one-step retirement. | owner_protocol::decision_rules::end_negotiation
    fn drop(&mut self) {
        let mut state = self.evidence.0.lock().unwrap();
        state.negotiations = decision_rules::end_negotiation(state.negotiations)
            .unwrap_or_else(|| state.negotiations - 1);
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
