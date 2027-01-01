//! When an admission is looked up, repeated, recovered or taken on the direct path.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("admission_rules_spec.rs");

use super::caller_rules::{Caller, Credential, Interface};
use crate::agent_command_worker::waiting_rules::WorkState;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Allow,
    Deny,
    Abort,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Work {
    Message,
    Steer,
    Interrupt,
    Answer(Decision),
}

/// How the store answered a reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreEnd {
    Created,
    Existing,
    /// The transaction was stopped before its commit.
    KnownAborted,
    Conflict,
    /// A commit may have happened.
    Unavailable,
    /// The answer says nothing about the command itself.
    Undecided,
    Refused,
}

// Rule — A caller that pinned the binding policy is admitted only under the same revision. Without a binding, an external event must not meet a binding that checks its sender.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures pinned_binding_rule(pinned, current, external_event, checks_sender, holds)))]
pub fn pinned_binding(
    pinned: Option<Option<u64>>,
    current: Option<u64>,
    external_event: bool,
    checks_sender: bool,
) -> bool {
    match (pinned, current) {
        (None, _) => true,
        (Some(Some(pinned)), Some(current)) => pinned == current,
        (Some(Some(_)), None) => false,
        (Some(None), Some(_)) => !external_event || !checks_sender,
        (Some(None), None) => true,
    }
}

// Rule — An answer needs the capability for suggested replies, and every command needs the consent to its task.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures task_refused_rule(answers, may_answer, task_allowed, refused)))]
pub fn task_refused(answers: bool, may_answer: bool, task_allowed: bool) -> bool {
    !task_allowed || (answers && !may_answer)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FirstLookup {
    Skip,
    AnyInterface,
    SameInterface,
}

// Rule — A command that needs money or is refused is first looked up, so that its old receipt stays readable. A caller can ask for the same lookup within its own interface.
#[cfg_attr(verus_keep_ghost, verus_spec(lookup => ensures first_lookup_rule(needs_money, refused, asked, lookup)))]
pub fn first_lookup(needs_money: bool, refused: bool, asked: bool) -> FirstLookup {
    if needs_money || refused {
        FirstLookup::AnyInterface
    } else if asked {
        FirstLookup::SameInterface
    } else {
        FirstLookup::Skip
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refresh {
    Disabled,
    Creation,
    Retained,
    RetainedControl,
}

// Rule — An admission is repeated only when its observation can be refreshed and another attempt is left.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures may_refresh_rule(refresh, attempt, attempts, may)))]
pub fn may_refresh(refresh: Refresh, attempt: usize, attempts: usize) -> bool {
    !matches!(refresh, Refresh::Disabled) && attempt < attempts && attempts - attempt > 1
}

// Rule — Only a transaction that is known to have stopped before its commit is repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(repeats => ensures repeats_admission_rule(end, may_refresh, repeats)))]
pub fn repeats_admission(end: StoreEnd, may_refresh: bool) -> bool {
    may_refresh && matches!(end, StoreEnd::KnownAborted)
}

// Rule — Only a message through the API without any binding recovers an older receipt after a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(recovers => ensures recovers_receipt_rule(pinned, binding, interface, work, recovers)))]
pub fn recovers_receipt(
    pinned: Option<Option<u64>>,
    binding: Option<u64>,
    interface: Interface,
    work: Work,
) -> bool {
    pinned.is_none()
        && binding.is_none()
        && matches!(interface, Interface::Api)
        && matches!(work, Work::Message)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
    Keep,
    /// The commit may have happened. Any receipt of the key is the answer.
    Uncertain,
    /// The command was not written. Only an ended command is the answer.
    Stale,
}

// Rule — An uncertain commit, a conflict and a known abort ask for the receipt once more. Every other answer stays.
#[cfg_attr(verus_keep_ghost, verus_spec(recovery => ensures conflict_recovery_rule(end, recovery)))]
pub fn conflict_recovery(end: StoreEnd) -> Recovery {
    match end {
        StoreEnd::Unavailable => Recovery::Uncertain,
        StoreEnd::Conflict | StoreEnd::KnownAborted => Recovery::Stale,
        _ => Recovery::Keep,
    }
}

// Rule — After an uncertain commit every receipt of the key answers. After a conflict only the receipt of an ended command does.
#[cfg_attr(verus_keep_ghost, verus_spec(answers => ensures recovered_receipt_rule(recovery, state, answers)))]
pub fn recovered_receipt(recovery: Recovery, state: WorkState) -> bool {
    match recovery {
        Recovery::Keep => false,
        Recovery::Uncertain => true,
        Recovery::Stale => matches!(state, WorkState::Ended),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Owner<'a> {
    pub person: bool,
    pub subject: &'a str,
}

// Rule — Two owners are the same only with the same kind and the same subject.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_owner_rule(left, right, same)))]
pub fn same_owner(left: Owner<'_>, right: Owner<'_>) -> bool {
    left.person == right.person && left.subject == right.subject
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Authority<'a> {
    pub id: &'a str,
    pub policy_revision: u64,
    pub grant_revision: Option<u64>,
    pub replay_principal: Option<&'a str>,
}

// Rule — Two authorities are the same only in all four values.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_authority_rule(left, right, same)))]
pub fn same_authority(left: Authority<'_>, right: Authority<'_>) -> bool {
    let same_principal = match (left.replay_principal, right.replay_principal) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    let same_grant = match (left.grant_revision, right.grant_revision) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    left.id == right.id
        && left.policy_revision == right.policy_revision
        && same_grant
        && same_principal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Policy<'a> {
    pub sandbox: &'a str,
    pub sandbox_created_at: &'a str,
    pub revision: u64,
}

// Rule — Two policy observations are the same only for the same Sandbox, its creation and its policy revision.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_policy_rule(left, right, same)))]
pub fn same_policy(left: Policy<'_>, right: Policy<'_>) -> bool {
    left.revision == right.revision
        && left.sandbox == right.sandbox
        && left.sandbox_created_at == right.sandbox_created_at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Observation<'a> {
    pub scope: &'a str,
    pub owner: Owner<'a>,
    pub authority: Authority<'a>,
    pub policy: Policy<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshRefusal {
    Scope,
    Authorization,
    Policy,
    Target,
}

// Rule — A refreshed admission must keep its key scope and owner, its authority and its policy, in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures changed_observation_rule(expected, fresh, refusal)))]
pub fn changed_observation(
    expected: Observation<'_>,
    fresh: Observation<'_>,
) -> Option<RefreshRefusal> {
    if fresh.scope != expected.scope || !same_owner(fresh.owner, expected.owner) {
        Some(RefreshRefusal::Scope)
    } else if !same_authority(fresh.authority, expected.authority) {
        Some(RefreshRefusal::Authorization)
    } else if !same_policy(fresh.policy, expected.policy) {
        Some(RefreshRefusal::Policy)
    } else {
        None
    }
}

// Rule — One changed field of the target refuses the refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures changed_target_rule(changed_fields, refusal)))]
pub fn changed_target(changed_fields: usize) -> Option<RefreshRefusal> {
    if changed_fields == 0 {
        None
    } else {
        Some(RefreshRefusal::Target)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshDecision {
    Retry,
    RecoverTerminal,
    Conflict,
}

// Rule — An unchanged observation is repeated. A changed one within the same scope and without a binding may still recover an ended command.
#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures refresh_decision_rule(refusal, binding, decision)))]
pub fn refresh_decision(refusal: Option<RefreshRefusal>, binding: Option<u64>) -> RefreshDecision {
    match refusal {
        None => RefreshDecision::Retry,
        Some(RefreshRefusal::Scope) => RefreshDecision::Conflict,
        Some(_) if binding.is_none() => RefreshDecision::RecoverTerminal,
        Some(_) => RefreshDecision::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Direct<'a> {
    pub work: Work,
    /// The approval is answered by a signed-in person.
    pub answered_by_person: bool,
    pub expected_revision: Option<u64>,
    pub requested_model: Option<&'a str>,
    pub may_use_sandboxes: bool,
    pub credential: Credential,
    pub caller: Caller,
    pub actor: Option<&'a str>,
    pub subject: &'a str,
    /// What is left of the credential in nanoseconds.
    pub credential_left: Option<u128>,
}

// Rule — The direct path needs a store and an access service that carry the whole admission in one transaction, and no funding.
#[cfg_attr(verus_keep_ghost, verus_spec(supported => ensures direct_supported_rule(needs_credit, folds_claim, direct_access, supported)))]
pub fn direct_supported(needs_credit: bool, folds_claim: bool, direct_access: bool) -> bool {
    !needs_credit && folds_claim && direct_access
}

// Rule — The direct path is for a person or an API client without delegation that acts for itself, with a live credential of its own and without an observed revision or model.
#[cfg_attr(verus_keep_ghost, verus_spec(direct => ensures direct_caller_rule(request, direct)))]
pub fn direct_caller(request: Direct<'_>) -> bool {
    let own_subject = match request.actor {
        Some(actor) => actor == request.subject,
        None => false,
    };
    let live = match request.credential_left {
        Some(left) => left != 0,
        None => true,
    };
    (!matches!(request.work, Work::Answer(_)) || request.answered_by_person)
        && request.expected_revision.is_none()
        && request.requested_model.is_none()
        && request.may_use_sandboxes
        && !matches!(
            request.credential,
            Credential::Binding | Credential::RequestBoundRead
        )
        && own_subject
        && matches!(request.caller, Caller::Human | Caller::Api)
        && live
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Predecessor {
    Absent,
    Turn,
    Refused,
}

// Rule — The direct path takes a command only under its expected key, without funding, without a task consent and without an earlier turn that it must follow.
#[cfg_attr(verus_keep_ghost, verus_spec(direct => ensures direct_command_rule(key, expected, needs_money, consents, predecessor, direct)))]
pub fn direct_command(
    key: &str,
    expected: &str,
    needs_money: bool,
    consents: bool,
    predecessor: Predecessor,
) -> bool {
    key == expected && !needs_money && !consents && matches!(predecessor, Predecessor::Absent)
}

// Rule — The store must return the command that this call has named.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures own_command_rule(saved, named, own)))]
pub fn own_command(saved: &str, named: &str) -> bool {
    saved == named
}

// Rule — A worker is woken only for a Stop that this call has created, and not for a repeated answer.
#[cfg_attr(verus_keep_ghost, verus_spec(created => ensures new_stop_rule(work, named, saved, created)))]
pub fn new_stop(work: Work, named: &str, saved: &str) -> bool {
    matches!(work, Work::Interrupt) && named == saved
}

// Rule — Only the ready owner of the Agent with a current authority wakes its worker.
#[cfg_attr(verus_keep_ghost, verus_spec(wakes => ensures wakes_worker_rule(ready, current, wakes)))]
pub fn wakes_worker(ready: bool, current: bool) -> bool {
    ready && current
}
