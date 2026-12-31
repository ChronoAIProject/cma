//! Decisions made from Agent and reconciliation operation facts.

use std::cmp::Ordering;

use cma_sandbox_domain::{
    first_message_shape::FirstMessageDelivery,
    lease::ActiveOpLease,
    profiles::{PermissionLevel, ThinkingEffort},
    status::AgentStatus,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operation_rules_spec.rs");

// Rule — Only the two durable runtime replacement refusals enter the replacement retry class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replaced_runtime_rule(detail, result)))]
pub fn replaced_runtime(detail: &str) -> bool {
    detail == "bound runtime process was replaced; durable recovery is pending"
        || detail == "retiring native runtime process was replaced"
}

// Rule — A persisted probe interval is identified by at least the required delay from its observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures published_probe_rule(updated, ready, interval, result)))]
pub fn published_probe(updated: u64, ready: u64, interval: u64) -> bool {
    ready.saturating_sub(updated) >= interval
}

// Rule — The first post-refusal observation has no delay; repeated stale acquisition doubles a matching retained delay, with a two-second floor and a control-specific cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_delay_rule(sampled, previous, control, result)))]
pub fn acquisition_delay(sampled: bool, previous: Option<u64>, control: bool) -> u64 {
    if !sampled {
        return 0;
    }
    let cap = if control { 4 } else { 30 };
    let delay = match previous {
        None => 2,
        Some(seconds) => seconds.saturating_mul(2).max(2),
    };
    delay.min(cap)
}

// Rule — Progress may advance both durable sequences but never regress either.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_progress_rule(original, current, result)))]
pub fn observation_progress(original: (u64, u64), current: (u64, u64)) -> bool {
    current.0 >= original.0 && current.1 >= original.1
}

// Rule — A persisted timestamp before the Unix epoch cannot supply cleanup lease expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_expiry_millis_rule(stored, result)))]
pub fn cleanup_expiry_millis(stored: i64) -> Option<u64> {
    if stored < 0 {
        None
    } else {
        Some(stored as u64)
    }
}

// Rule — Cleanup requires the exact holder, positive current custody and time strictly before expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_lease_rule(holder, owner, fence, current_fence, now_to_expiry, result)))]
pub fn cleanup_lease(
    holder: &str,
    owner: &str,
    fence: u64,
    current_fence: u64,
    now_to_expiry: Option<Ordering>,
) -> bool {
    holder == owner
        && fence != 0
        && fence == current_fence
        && matches!(now_to_expiry, Some(Ordering::Less))
}

// Rule — An observed error closes admission permanently; a new operation needs a spare slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures batch_slot_rule(error_observed, active, limit, result)))]
pub fn batch_slot(error_observed: bool, active: usize, limit: usize) -> bool {
    !error_observed && active < limit
}

// Rule — Binding hold delays start at thirty seconds, double through four attempts, and are capped at five minutes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_retry_rule(attempts, result)))]
pub fn binding_retry(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 30,
        2 => 60,
        3 => 120,
        4 => 240,
        _ => 300,
    }
}

// Rule — The direct-update lane retries with the bounded five-entry schedule.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_retry_rule(attempts, result)))]
pub fn direct_retry(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 250,
        2 => 500,
        3 => 1000,
        4 => 2000,
        _ => 5000,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QueuedUpdate<'a> {
    pub target: &'a str,
    pub started: bool,
    pub failed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ManualUpdate<'a> {
    Schedule { target: &'a str, followup: bool },
    AlreadyActiveOrOpen,
    None,
}

// Rule — An active original-image revive's retained target takes precedence. Otherwise only an unstarted, nonfailed manual request on an active or paused bound Sandbox is schedulable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manual_update_rule(followup, queued, active, paused, in_flight, retained, result)))]
pub fn manual_update<'a>(
    followup: Option<&'a str>,
    queued: Option<QueuedUpdate<'a>>,
    active: bool,
    paused: bool,
    in_flight: bool,
    retained: bool,
) -> ManualUpdate<'a> {
    if active {
        if let Some(target) = followup {
            if in_flight || !retained {
                return ManualUpdate::AlreadyActiveOrOpen;
            }
            return ManualUpdate::Schedule {
                target,
                followup: true,
            };
        }
    }
    let Some(request) = queued else {
        return ManualUpdate::None;
    };
    if request.started || request.failed || in_flight || !(active || paused) || !retained {
        ManualUpdate::AlreadyActiveOrOpen
    } else {
        ManualUpdate::Schedule {
            target: request.target,
            followup: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeHold {
    Startup,
    Ledger,
    Other,
}

// Rule — Only the two exact, source-owned runtime hold codes classify as holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_hold_rule(class, result)))]
pub fn runtime_hold(class: &str) -> RuntimeHold {
    if class == "agent_runtime_startup_hold" {
        RuntimeHold::Startup
    } else if class == "agent_runtime_ledger_hold" {
        RuntimeHold::Ledger
    } else {
        RuntimeHold::Other
    }
}

// Rule — A ledger hold advances the warning count by one, saturating at the largest representable count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_hold_total_rule(previous, result)))]
pub fn ledger_hold_total(previous: u64) -> u64 {
    previous.saturating_add(1)
}

// Rule — Immutable runtime skill locators must be bounded HTTPS URLs with a host, without user credentials or a fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_locator_rule(bytes, scheme, host, username_absent, password_absent, fragment_absent, result)))]
pub fn skill_locator(
    bytes: usize,
    scheme: &str,
    host: bool,
    username_absent: bool,
    password_absent: bool,
    fragment_absent: bool,
) -> bool {
    bytes <= 2048
        && scheme == "https"
        && host
        && username_absent
        && password_absent
        && fragment_absent
}

// Rule — A hold may retire only when its revision has been reached and every retained resource alias is still protected by the current Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retire_binding_hold_rule(held_revision, current_revision, exact_owner, handles, volumes, storage, claims, result)))]
pub fn retire_binding_hold(
    held_revision: u64,
    current_revision: u64,
    exact_owner: bool,
    handles: bool,
    volumes: bool,
    storage: bool,
    claims: bool,
) -> bool {
    held_revision <= current_revision && exact_owner && handles && volumes && storage && claims
}

// Rule — Retained turn custody is unchanged only for the same operation, kind, phase, fences, holder and deadline, allowing lease renewal in the forward direction only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_custody_rule(observed, current, result)))]
pub fn turn_custody(observed: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>) -> bool {
    match (observed, current) {
        (None, None) => true,
        (Some(observed), Some(current)) => {
            let observed = observed.observe();
            let current = current.observe();
            current.id == observed.id
                && current.kind as u8 == observed.kind as u8
                && current.phase as u8 == observed.phase as u8
                && current.fence == observed.fence
                && current.origin == observed.origin
                && current.owner == observed.owner
                && current.deadline_ms == observed.deadline_ms
                && current.until_ms >= observed.until_ms
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DispatchIdentity<'a> {
    pub origin: &'a str,
    pub text: &'a str,
    pub digest: &'a str,
    pub attempt: u32,
    pub recovery_generation: u32,
    pub dispatch_generation: u64,
    pub fence_sequence: u64,
    pub turn_sequence: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DispatchObservation<'a> {
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub message: Option<(FirstMessageDelivery, DispatchIdentity<'a>)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FirstDispatch {
    Keep,
    Refuse,
    ValidateNew { eligible: bool },
}

// Rule — Retain an identical first dispatch. A newly recorded prompt needs validation and is eligible only on two Ready, idle observations with unissued dispatch coordinates and queued delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_dispatch_rule(observed, current, result)))]
pub fn first_dispatch(
    observed: DispatchObservation<'_>,
    current: DispatchObservation<'_>,
) -> FirstDispatch {
    match (observed.message, current.message) {
        (None, None) => FirstDispatch::Keep,
        (Some(_), None) => FirstDispatch::Refuse,
        (None, Some((delivery, identity))) => FirstDispatch::ValidateNew {
            eligible: matches!(observed.status, AgentStatus::Ready)
                && matches!(current.status, AgentStatus::Ready)
                && observed.active_turn.is_none()
                && current.active_turn.is_none()
                && matches!(delivery, FirstMessageDelivery::Queued)
                && identity.attempt == 0
                && identity.recovery_generation == 0
                && identity.dispatch_generation == 0
                && identity.fence_sequence == 0
                && identity.turn_sequence.is_none(),
        },
        (Some((_, observed)), Some((_, current))) => {
            if current.origin == observed.origin
                && current.text == observed.text
                && current.digest == observed.digest
                && current.attempt == observed.attempt
                && current.recovery_generation == observed.recovery_generation
                && current.dispatch_generation == observed.dispatch_generation
                && current.fence_sequence == observed.fence_sequence
                && current.turn_sequence == observed.turn_sequence
            {
                FirstDispatch::Keep
            } else {
                FirstDispatch::Refuse
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoverySettings<'a> {
    pub model: &'a str,
    pub reasoning_effort: ThinkingEffort,
    pub permission_mode: PermissionLevel,
    pub system_prompt: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryIdentity<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub created_at: &'a str,
    pub revision: u64,
    pub last_seq: u64,
    pub conversation: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub operation_fence: u64,
    pub settings: Option<RecoverySettings<'a>>,
}

// Rule — A recovery publication requires the same Agent, owner, birth identity, prompt/receiver generation, active turn, work fence and recorded settings, with no regression of durable revisions or sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_identity_rule(observed, current, result)))]
pub fn recovery_identity(observed: RecoveryIdentity<'_>, current: RecoveryIdentity<'_>) -> bool {
    let conversation_matches = match (observed.conversation, current.conversation) {
        (None, None) => true,
        (Some(observed), Some(current)) => observed == current,
        _ => false,
    };
    current.agent == observed.agent
        && current.owner == observed.owner
        && current.created_at == observed.created_at
        && current.revision >= observed.revision
        && current.last_seq >= observed.last_seq
        && conversation_matches
        && current.runtime_generation == observed.runtime_generation
        && current.active_turn == observed.active_turn
        && current.operation_fence == observed.operation_fence
        && match (observed.settings, current.settings) {
            (None, None) => true,
            (Some(before), Some(after)) => {
                let system_prompt_matches = match (before.system_prompt, after.system_prompt) {
                    (None, None) => true,
                    (Some(before), Some(after)) => before == after,
                    _ => false,
                };
                before.model == after.model
                    && before.reasoning_effort as u8 == after.reasoning_effort as u8
                    && before.permission_mode as u8 == after.permission_mode as u8
                    && system_prompt_matches
            }
            _ => false,
        }
}

// Rule — A protected Sandbox identity or runtime handle is sufficient to keep a runtime out of orphan cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_protection_rule(sandbox, handle, result)))]
pub fn runtime_protection(sandbox: bool, handle: bool) -> bool {
    sandbox || handle
}

// Rule — Any retained home alias protects its allocation from orphan cleanup, including the recorded storage generation and native claim UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_protection_rule(sandbox, volume, storage, claim, result)))]
pub fn home_protection(sandbox: bool, volume: bool, storage: bool, claim: bool) -> bool {
    sandbox || volume || storage || claim
}

// Rule — A protected Sandbox identity, home volume, or native claim UID excludes the claim from orphan cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_protection_rule(sandbox, volume, claim, result)))]
pub fn claim_protection(sandbox: bool, volume: bool, claim: bool) -> bool {
    sandbox || volume || claim
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupAction {
    Stop,
    Delete,
    Other,
}

// Rule — Cleanup retry requires an executing Stop or Delete operation for the matching Agent lifecycle status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_operation_rule(status, lease, result)))]
pub fn cleanup_operation(status: CleanupAction, lease: Option<(bool, CleanupAction)>) -> bool {
    match (status, lease) {
        (CleanupAction::Stop, Some((executing, CleanupAction::Stop)))
        | (CleanupAction::Delete, Some((executing, CleanupAction::Delete))) => executing,
        _ => false,
    }
}

// Rule — Protect an exact identifier only when it occurs in the supplied aliases.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_alias_member_rule(aliases, id, result)))]
pub fn binding_alias_member(aliases: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= aliases.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] aliases@[i])@ != id@,
        decreases aliases.len() - index,
    ))]
    while index < aliases.len() {
        if aliases[index] == id {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — The current set covers a held category only when every exact held alias remains present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_alias_subset_rule(held, current, result)))]
pub fn binding_alias_subset(held: &[&str], current: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= held.len(),
        forall|i: int| 0 <= i < index ==> binding_alias_contains(current@, #[trigger] held@[i]),
        decreases held.len() - index,
    ))]
    while index < held.len() {
        if !binding_alias_member(current, held[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Startup binding requires a strictly positive concurrency limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_batch_limit_rule(limit, result)))]
pub fn startup_batch_limit(limit: usize) -> bool {
    limit > 0
}

// Rule — Admit precisely one operation and retain the highest observed number of active operations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_batch_started_rule(started, peak, active, result)))]
pub fn startup_batch_started(started: usize, peak: usize, active: usize) -> Option<(usize, usize)> {
    Some((started.checked_add(1)?, peak.max(active)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StartupBatchSettlement<E> {
    pub settled: usize,
    pub deferred: usize,
    pub succeeded: bool,
    pub error: Option<E>,
}

// Rule — Each observed completion adds one settlement. Only a deferred observation increments its own count. The first observed error remains authoritative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_batch_settled_rule(settled, deferred, first_error, outcome, result)))]
pub fn startup_batch_settled<E>(
    settled: usize,
    deferred: usize,
    first_error: Option<E>,
    outcome: Result<bool, E>,
) -> Option<StartupBatchSettlement<E>> {
    let settled = settled.checked_add(1)?;
    let (deferred, succeeded, error) = match outcome {
        Ok(true) => (deferred, true, first_error),
        Ok(false) => (deferred.checked_add(1)?, false, first_error),
        Err(error) => {
            let error = match first_error {
                Some(first) => Some(first),
                None => Some(error),
            };
            (deferred, false, error)
        }
    };
    Some(StartupBatchSettlement {
        settled,
        deferred,
        succeeded,
        error,
    })
}

// Rule — Advance the checkpoint through exactly the leading successful admissions, independent of completion order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_batch_prefix_rule(succeeded, result)))]
pub fn startup_batch_prefix(succeeded: &[bool]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= succeeded.len(),
        forall|i: int| 0 <= i < index ==> #[trigger] succeeded@[i],
        decreases succeeded.len() - index,
    ))]
    while index < succeeded.len() {
        if !succeeded[index] {
            return index;
        }
        index += 1;
    }
    index
}

// Rule — Record one saturated attempt and announce it only when no first attempt has been announced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_update_attempt_rule(previous, announced, result)))]
pub fn direct_update_attempt(previous: u32, announced: bool) -> (u32, bool) {
    (previous.saturating_add(1), !announced)
}

// Rule — Preserve a deadline already past. Otherwise keep the earlier of the existing deadline and the remaining sixty-second admission budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_update_deadline_rule(elapsed_nanos, previous_nanos, result)))]
pub fn direct_update_deadline(elapsed_nanos: u128, previous_nanos: Option<u128>) -> Option<u64> {
    let Some(previous) = previous_nanos else {
        return None;
    };
    let remaining = 60_000_000_000u128.saturating_sub(elapsed_nanos);
    Some(previous.min(remaining) as u64)
}

// Rule — Choose the earliest due entry, resolving equal times in the original key order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_ready_index_rule(elapsed, result)))]
pub fn direct_ready_index(elapsed: &[Option<u128>]) -> Option<usize> {
    let mut selected: Option<(usize, u128)> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= elapsed.len(),
        match selected {
            None => forall|i: int| 0 <= i < index ==> (#[trigger] elapsed@[i]).is_none(),
            Some((choice, age)) => choice < index && direct_ready_winner(elapsed@, index as int, choice as int, age),
        },
        decreases elapsed.len() - index,
    ))]
    while index < elapsed.len() {
        if let Some(age) = elapsed[index] {
            match selected {
                Some((_, earlier_age)) if earlier_age >= age => {}
                _ => selected = Some((index, age)),
            }
        }
        index += 1;
    }
    match selected {
        Some((choice, _)) => Some(choice),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectQueueIngest {
    Keep,
    Wake,
    Insert { budget_ns: u64 },
    Full,
}

// Rule — Existing hints are coalesced before the queue cap. Only a future retry advances to now. A new key may enter below the cap with the exact admission budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_queue_ingest_rule(existing, size, result)))]
pub fn direct_queue_ingest(existing: Option<i128>, size: usize) -> DirectQueueIngest {
    match existing {
        Some(remaining) if remaining > 0 => DirectQueueIngest::Wake,
        Some(_) => DirectQueueIngest::Keep,
        None if size >= 1024 => DirectQueueIngest::Full,
        None => DirectQueueIngest::Insert {
            budget_ns: 60_000_000_000,
        },
    }
}

// Rule — Select the earliest retry in the supplied key order, including past and exact current timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_wakeup_index_rule(times, result)))]
pub fn direct_wakeup_index(times: &[i128]) -> Option<usize> {
    if times.is_empty() {
        return None;
    }
    let mut choice = 0;
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 < index <= times.len(),
        choice < index,
        forall|i: int| 0 <= i < index
            ==> (#[trigger] times@[i]) >= times@[choice as int]
                && (times@[i] == times@[choice as int] ==> choice <= i),
        decreases times.len() - index,
    ))]
    while index < times.len() {
        if times[index] < times[choice] {
            choice = index;
        }
        index += 1;
    }
    Some(choice)
}

// Rule — Express the exact duration on either side of a common clock origin without narrowing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_timer_coordinate_rule(seconds, nanos, future, result)))]
pub fn direct_timer_coordinate(seconds: u64, nanos: u32, future: bool) -> i128 {
    let total = (seconds as i128) * 1_000_000_000 + nanos as i128;
    if future {
        total
    } else {
        -total
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectQueueProgress {
    pub attempts: u32,
    pub announced: bool,
    pub deadline: i128,
    pub wake: i128,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectQueueFinish {
    Ignore,
    Expired,
    Full,
    Insert,
    Merge {
        attempts: u32,
        announced: bool,
        keep_deadline: bool,
        keep_wake: bool,
    },
}

// Rule — Requeue only a deferred result strictly before its deadline. An existing key merges the greater count, any announcement and the earlier deadline and wake, even at capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_queue_finish_rule(entry, retry, existing, size, result)))]
pub fn direct_queue_finish(
    entry: DirectQueueProgress,
    retry: Option<i128>,
    existing: Option<DirectQueueProgress>,
    size: usize,
) -> DirectQueueFinish {
    let Some(retry) = retry else {
        return DirectQueueFinish::Ignore;
    };
    if retry >= entry.deadline {
        return DirectQueueFinish::Expired;
    }
    if let Some(existing) = existing {
        DirectQueueFinish::Merge {
            attempts: existing.attempts.max(entry.attempts),
            announced: existing.announced || entry.announced,
            keep_deadline: existing.deadline <= entry.deadline,
            keep_wake: existing.wake <= retry,
        }
    } else if size >= 1024 {
        DirectQueueFinish::Full
    } else {
        DirectQueueFinish::Insert
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingAliases<'a> {
    pub ids: &'a [&'a str],
    pub handles: &'a [&'a str],
    pub volumes: &'a [&'a str],
    pub storage_generations: &'a [&'a str],
    pub claims: &'a [&'a str],
}

// Rule — A fresh Sandbox read may retire its hold when it reaches the held revision, owns every held ID, and still covers every retained handle, volume, storage generation and native claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_retirement_aliases_rule(id, held_revision, current_revision, held, current, result)))]
pub fn binding_retirement_aliases(
    id: &str,
    held_revision: u64,
    current_revision: u64,
    held: BindingAliases<'_>,
    current: BindingAliases<'_>,
) -> bool {
    let owner_only = &[id];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(owner_only@.len() == 1 && owner_only@[0]@ == id@);
    }
    retire_binding_hold(
        held_revision,
        current_revision,
        binding_alias_subset(held.ids, owner_only),
        binding_alias_subset(held.handles, current.handles),
        binding_alias_subset(held.volumes, current.volumes),
        binding_alias_subset(held.storage_generations, current.storage_generations),
        binding_alias_subset(held.claims, current.claims),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingHoldIdentity<'a> {
    pub key: &'a str,
    pub ids: &'a [&'a str],
    pub reason: &'a str,
    pub revision_churn: bool,
}

// Rule — An own-hold query needs at least one matching exact key and no rejecting reference. Exclusive queries also forbid an alias in the own hold. Manual updates instead require a recorded revision race.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_only_own_hold_rule(holds, id, manual_update, result)))]
pub fn binding_only_own_hold(
    holds: &[BindingHoldIdentity<'_>],
    id: &str,
    manual_update: bool,
) -> bool {
    let owner_only = &[id];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(owner_only@.len() == 1 && owner_only@[0]@ == id@);
    }
    let mut index = 0;
    let mut matched = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= holds.len(),
        owner_only@.len() == 1 && owner_only@[0]@ == id@,
        matched <==> (exists|i: int| 0 <= i < index
            && binding_alias_contains((#[trigger] holds@[i]).ids@, id)),
        forall|i: int| 0 <= i < index
            ==> !binding_hold_rejects(#[trigger] holds@[i], id, manual_update),
        decreases holds.len() - index,
    ))]
    while index < holds.len() {
        let hold = &holds[index];
        if binding_alias_member(hold.ids, id) {
            if hold.key != id {
                return false;
            }
            let permitted = if manual_update {
                crate::retry_rules::manual_hold(hold.reason, hold.revision_churn)
            } else {
                binding_alias_subset(hold.ids, owner_only)
            };
            if !permitted {
                return false;
            }
            matched = true;
        }
        index += 1;
    }
    matched
}

// Rule — Only observations with an exact protected runtime handle contribute a Sandbox ID. Keep every matched observation in input order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_runtime_alias_selection_rule(handles, observed, result)))]
pub fn binding_runtime_alias_selection<'a>(
    handles: &[&str],
    observed: &[(&str, &'a str)],
) -> Vec<&'a str> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= observed.len(),
        selected@ == binding_runtime_alias_prefix(handles@, observed@, index as int),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let (handle, sandbox) = observed[index];
        let matched = binding_alias_member(handles, handle);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(binding_runtime_alias_prefix, 2);
        }
        if matched {
            selected.push(sandbox);
        }
        index += 1;
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingAuthorityHome<'a> {
    pub sandbox: &'a str,
    pub volume: &'a str,
    pub receipt: Option<(&'a str, Option<&'a str>)>,
    pub assigned_claim: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingAuthoritySandbox<'a> {
    pub sandbox: &'a str,
    pub runtime: Option<&'a str>,
    pub suspended_runtime: Option<&'a str>,
    pub home: Option<BindingAuthorityHome<'a>>,
    pub superseded: &'a [BindingAuthorityHome<'a>],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingAuthorityAlias<'a> {
    Sandbox(&'a str),
    Runtime(&'a str),
    Home(&'a str),
    StorageGeneration(&'a str),
    Claim(&'a str),
}

// Rule — Retain the actual Home allocation, its stored generation and both independent claim UID sources.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures binding_authority_home_rule(old(aliases)@, home, final(aliases)@)))]
pub fn append_binding_authority_home<'a>(
    aliases: &mut Vec<BindingAuthorityAlias<'a>>,
    home: BindingAuthorityHome<'a>,
) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before = aliases@; }
    aliases.push(BindingAuthorityAlias::Sandbox(home.sandbox));
    aliases.push(BindingAuthorityAlias::Home(home.volume));
    if let Some((generation, receipt_claim)) = home.receipt {
        aliases.push(BindingAuthorityAlias::StorageGeneration(generation));
        if let Some(claim) = receipt_claim {
            aliases.push(BindingAuthorityAlias::Claim(claim));
        }
    }
    if let Some(claim) = home.assigned_claim {
        aliases.push(BindingAuthorityAlias::Claim(claim));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(aliases@ =~= before + binding_authority_home_aliases(home));
    }
}

// Rule — A Sandbox contributes both retained runtime identities and every current or superseded Home it holds.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures binding_authority_sandbox_rule(old(aliases)@, sandbox, final(aliases)@)))]
pub fn append_binding_authority_sandbox<'a>(
    aliases: &mut Vec<BindingAuthorityAlias<'a>>,
    sandbox: BindingAuthoritySandbox<'a>,
) {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before = aliases@; }
    aliases.push(BindingAuthorityAlias::Sandbox(sandbox.sandbox));
    if let Some(runtime) = sandbox.runtime {
        aliases.push(BindingAuthorityAlias::Runtime(runtime));
    }
    if let Some(runtime) = sandbox.suspended_runtime {
        aliases.push(BindingAuthorityAlias::Runtime(runtime));
    }
    if let Some(home) = sandbox.home {
        append_binding_authority_home(aliases, home);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= sandbox.superseded.len(),
        aliases@ == before + binding_authority_head(sandbox)
            + binding_authority_homes(sandbox.superseded@, index as int),
        decreases sandbox.superseded.len() - index,
    ))]
    while index < sandbox.superseded.len() {
        append_binding_authority_home(aliases, sandbox.superseded[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(binding_authority_homes, 2); }
        index += 1;
    }
}

// Rule — Build protection from the complete durable authority inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_authority_population_rule(sandboxes, result)))]
pub fn binding_authority_population<'a>(
    sandboxes: &[BindingAuthoritySandbox<'a>],
) -> Vec<BindingAuthorityAlias<'a>> {
    let mut aliases = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= sandboxes.len(),
        aliases@ == binding_authority_sequence(sandboxes@, index as int),
        decreases sandboxes.len() - index,
    ))]
    while index < sandboxes.len() {
        append_binding_authority_sandbox(&mut aliases, sandboxes[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(binding_authority_sequence, 2); }
        index += 1;
    }
    aliases
}

// Rule — Refresh runtime and Home aliases only on the exact pre-existing hold for the observed Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_existing_hold_rule(keys, sandbox, result)))]
pub fn binding_existing_hold(keys: &[&str], sandbox: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= keys.len(),
        forall|i: int| 0 <= i < index ==> (#[trigger] keys@[i])@ != sandbox@,
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if keys[index] == sandbox {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingHoldProgress {
    pub revision: u64,
    pub attempts: u32,
    pub churn: bool,
    pub retrying: Option<bool>,
}

// Rule — Always retain the greatest observed revision. At or after the deadline, admit one saturated attempt, clear churn and mark existing diagnostics retrying.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_begin_rule(previous, observed, elapsed, result)))]
pub fn binding_hold_begin(
    previous: BindingHoldProgress,
    observed: u64,
    elapsed: Option<u128>,
) -> (BindingHoldProgress, bool) {
    let revision = previous.revision.max(observed);
    if elapsed.is_some() {
        (
            BindingHoldProgress {
                revision,
                attempts: previous.attempts.saturating_add(1),
                churn: false,
                retrying: match previous.retrying {
                    Some(_) => Some(true),
                    None => None,
                },
            },
            true,
        )
    } else {
        (
            BindingHoldProgress {
                revision,
                ..previous
            },
            false,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingHoldFailure<'a> {
    pub delay_seconds: u64,
    pub reason: &'a str,
    pub churn: bool,
    pub diagnostics: Option<(bool, bool)>,
}

// Rule — Failure keeps the reported reason and churn, selects the delay from the current attempt count and clears the diagnostic retry flag. Sample first-held time only when diagnostics exist and have no earlier sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_failure_rule(attempts, reason, churn, first_held, result)))]
pub fn binding_hold_failure<'a>(
    attempts: u32,
    reason: &'a str,
    churn: bool,
    first_held: Option<bool>,
) -> BindingHoldFailure<'a> {
    BindingHoldFailure {
        delay_seconds: binding_retry(attempts),
        reason,
        churn,
        diagnostics: match first_held {
            Some(recorded) => Some((!recorded, false)),
            None => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingAttemptFinish {
    Complete,
    Raced,
    RevisionRaced,
    Refused,
    Unavailable,
    Drop { completed: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingAttemptEffect {
    Remove,
    Keep {
        reason: &'static str,
        churn: bool,
        mark_unavailable: bool,
    },
    None,
}

// Rule — Success removes its hold. Every explicit refusal retains it with the exact retry reason and flags. Only a drop before completion records cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_attempt_effect_rule(finish, result)))]
pub fn binding_attempt_effect(finish: BindingAttemptFinish) -> BindingAttemptEffect {
    use BindingAttemptEffect::*;
    let (reason, churn, mark_unavailable) = match finish {
        BindingAttemptFinish::Complete => return Remove,
        BindingAttemptFinish::Raced => ("raced", false, false),
        BindingAttemptFinish::RevisionRaced => ("raced", true, false),
        BindingAttemptFinish::Refused => ("refused", false, false),
        BindingAttemptFinish::Unavailable => ("unavailable", false, true),
        BindingAttemptFinish::Drop { completed: true } => return None,
        BindingAttemptFinish::Drop { completed: false } => ("cancelled", false, false),
    };
    Keep {
        reason,
        churn,
        mark_unavailable,
    }
}

// Rule — A diagnostic owner is nonempty, within 512 UTF-8 bytes and free of Unicode control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_diagnostic_owner_rule(owner, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn binding_diagnostic_owner(owner: &str) -> bool {
    owner.as_bytes().len() <= 512
        && crate::reconciliation_startup_targets::rules::startup_target_alias_valid(owner)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BINDING_HOLD_SAMPLE_LIMIT: usize = 64;

// Rule — Cap the complete ordered input before applying any diagnostic qualification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_sample_window_rule(count, result)))]
pub fn binding_hold_sample_window(count: usize) -> (usize, bool) {
    (
        count.min(BINDING_HOLD_SAMPLE_LIMIT),
        count > BINDING_HOLD_SAMPLE_LIMIT,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingHoldSampleFacts {
    pub first_seen: bool,
    pub owner_present: bool,
    pub retrying: bool,
    pub adapter_unavailable: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingHoldSampleEntry {
    pub reason: crate::retry_rules::HoldSampleReason,
    pub retrying: bool,
    pub adapter_unavailable: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingHoldSampleDecision {
    Omit,
    Truncated,
    Include(BindingHoldSampleEntry),
}

// Rule — Omit unsampled holds. Truncate on incomplete or malformed sampled authority, otherwise retain its observed public reason, phase and unavailable flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_sample_decision_rule(id, reason, diagnostic, result)))]
#[allow(clippy::needless_as_bytes)]
pub fn binding_hold_sample_decision(
    id: &str,
    reason: &str,
    diagnostic: Option<BindingHoldSampleFacts>,
) -> BindingHoldSampleDecision {
    let Some(diagnostic) = diagnostic else {
        return BindingHoldSampleDecision::Omit;
    };
    if !diagnostic.first_seen {
        return BindingHoldSampleDecision::Omit;
    }
    if !diagnostic.owner_present
        || !crate::retry_rules::diagnostic_identity(
            id.as_bytes().len(),
            256,
            !id.chars().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == binding_sample_control(scalar)))]
                |scalar: char| {
                    // Unicode General Category Cc, UnicodeData.txt. https://www.unicode.org/Public/UCD/latest/ucd/UnicodeData.txt
                    scalar <= '\u{1f}' || ('\u{7f}' <= scalar && scalar <= '\u{9f}')
                },
            ),
        )
    {
        return BindingHoldSampleDecision::Truncated;
    }
    match crate::retry_rules::hold_sample_reason(reason) {
        Some(reason) => BindingHoldSampleDecision::Include(BindingHoldSampleEntry {
            reason,
            retrying: diagnostic.retrying,
            adapter_unavailable: diagnostic.adapter_unavailable,
        }),
        None => BindingHoldSampleDecision::Truncated,
    }
}

// Rule — Emit every qualified hold in source order. Truncation reflects either the input cap or any qualified-data refusal in the sampled prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_sample_selection_rule(decisions, input_truncated, result)))]
pub fn binding_hold_sample_selection(
    decisions: &[BindingHoldSampleDecision],
    input_truncated: bool,
) -> (Vec<(usize, BindingHoldSampleEntry)>, bool) {
    let mut truncated = input_truncated;
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= decisions.len(),
        selected@ == binding_sample_prefix(decisions@, index as int).0,
        truncated == (input_truncated || binding_sample_prefix(decisions@, index as int).1),
        decreases decisions.len() - index,
    ))]
    while index < decisions.len() {
        match decisions[index] {
            BindingHoldSampleDecision::Omit => {}
            BindingHoldSampleDecision::Truncated => truncated = true,
            BindingHoldSampleDecision::Include(entry) => selected.push((index, entry)),
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(binding_sample_prefix, 2); }
        index += 1;
    }
    (selected, truncated)
}

// Rule — A report bucket counts every hold with its exact reason. An empty bucket emits no event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_reason_count_rule(reasons, reason, result)))]
pub fn binding_hold_reason_count(reasons: &[&str], reason: &str) -> Option<usize> {
    let mut count = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        count <= index <= reasons.len(),
        count as int == binding_hold_reason_prefix(reasons@, reason@, index as int),
        decreases reasons.len() - index,
    ))]
    while index < reasons.len() {
        if reasons[index] == reason {
            count += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(binding_hold_reason_prefix, 2); }
        index += 1;
    }
    if count != 0 {
        Some(count)
    } else {
        None
    }
}

// Rule — Report the seven recognized reasons in their fixed order, with no event for an empty bucket.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_reason_report_rule(reasons, result)))]
pub fn binding_hold_reason_report(reasons: &[&str]) -> [(&'static str, Option<usize>); 7] {
    [
        ("cancelled", binding_hold_reason_count(reasons, "cancelled")),
        ("raced", binding_hold_reason_count(reasons, "raced")),
        ("deadline", binding_hold_reason_count(reasons, "deadline")),
        (
            "unavailable",
            binding_hold_reason_count(reasons, "unavailable"),
        ),
        ("corrupt", binding_hold_reason_count(reasons, "corrupt")),
        ("conflict", binding_hold_reason_count(reasons, "conflict")),
        ("refused", binding_hold_reason_count(reasons, "refused")),
    ]
}

// Rule — A configured sample determines availability. An enabled sample also publishes the full held count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_gauge_report_rule(configured, fallback, total, result)))]
pub fn binding_hold_gauge_report(
    configured: Option<bool>,
    fallback: bool,
    total: usize,
) -> (u8, Option<usize>) {
    if configured.unwrap_or(fallback) {
        (1, Some(total))
    } else {
        (0, None)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingHoldSampleTime<D> {
    Retrying,
    Deferred(D),
}

// Rule — A retrying hold carries no next retry time. A deferred hold carries the exact observed delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_hold_sample_time_rule(retrying, delay, result)))]
pub fn binding_hold_sample_time<D>(retrying: bool, delay: D) -> BindingHoldSampleTime<D> {
    if retrying {
        BindingHoldSampleTime::Retrying
    } else {
        BindingHoldSampleTime::Deferred(delay)
    }
}

// Rule — The process occupies the high word and the sampled sequence occupies the low word.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_attempt_identity_rule(process, sequence, result)))]
pub fn local_attempt_identity(process: u32, sequence: u64) -> u128 {
    let word = 18_446_744_073_709_551_616u128;
    let high = (process as u128) * word;
    high + sequence as u128
}

// Rule — Lifecycle continuation indices above six take the same final tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_continuation_rule(index, result)))]
pub fn lifecycle_continuation(index: u8) -> u8 {
    index.min(6)
}

// Rule — A diagnostic identifier uses exactly the first 32 bytes of the supplied key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_key_prefix_rule(key, result)))]
pub fn diagnostic_key_prefix(key: &[u8]) -> Option<&[u8]> {
    if key.len() < 32 {
        None
    } else {
        Some(key.split_at(32).0)
    }
}

// Rule — Elapsed lifecycle milliseconds above the output range saturate at the largest u64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_elapsed_ms_rule(milliseconds, result)))]
pub fn lifecycle_elapsed_ms(milliseconds: u128) -> u64 {
    milliseconds.min(u128::from(u64::MAX)) as u64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingProtectionRequest<'a> {
    Runtime {
        sandbox: &'a str,
        handle: &'a str,
    },
    Home {
        sandbox: &'a str,
        volume: &'a str,
        storage_generation: &'a str,
        claim: Option<&'a str>,
    },
    Claim {
        sandbox: &'a str,
        volume: &'a str,
        claim: &'a str,
    },
}

// Rule — A hold protects the requested resource exactly when it contains an alias of an applicable category for that resource.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reference_match_rule(aliases, request, result)))]
pub fn binding_reference_match(
    aliases: BindingAliases<'_>,
    request: BindingProtectionRequest<'_>,
) -> bool {
    match request {
        BindingProtectionRequest::Runtime { sandbox, handle } => runtime_protection(
            binding_alias_member(aliases.ids, sandbox),
            binding_alias_member(aliases.handles, handle),
        ),
        BindingProtectionRequest::Home {
            sandbox,
            volume,
            storage_generation,
            claim,
        } => home_protection(
            binding_alias_member(aliases.ids, sandbox),
            binding_alias_member(aliases.volumes, volume),
            binding_alias_member(aliases.storage_generations, storage_generation),
            match claim {
                Some(uid) => binding_alias_member(aliases.claims, uid),
                None => false,
            },
        ),
        BindingProtectionRequest::Claim {
            sandbox,
            volume,
            claim,
        } => claim_protection(
            binding_alias_member(aliases.ids, sandbox),
            binding_alias_member(aliases.volumes, volume),
            binding_alias_member(aliases.claims, claim),
        ),
    }
}

// Rule — An observed resource is protected when at least one actual hold matches one of its aliases.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_reference_protection_rule(holds, request, result)))]
pub fn binding_reference_protection(
    holds: &[BindingAliases<'_>],
    request: BindingProtectionRequest<'_>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= holds.len(),
        forall|i: int| 0 <= i < index ==> !binding_reference_matches(#[trigger] holds@[i], request),
        decreases holds.len() - index,
    ))]
    while index < holds.len() {
        if binding_reference_match(holds[index], request) {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Pending Home reconciliation waits for 300 elapsed seconds, then gets exactly five seconds. A missing or reversed clock sample is due.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_home_budget_rule(elapsed, result)))]
pub fn pending_home_budget_seconds(elapsed: Option<u64>) -> Option<u64> {
    match elapsed {
        Some(seconds) if seconds < 300 => None,
        _ => Some(5),
    }
}

// Rule — Scheduler telemetry carries the low 64 bits of the elapsed millisecond sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_elapsed_ms_rule(milliseconds, result)))]
pub fn scheduler_elapsed_ms(milliseconds: u128) -> u64 {
    (milliseconds % (u64::MAX as u128 + 1)) as u64
}
