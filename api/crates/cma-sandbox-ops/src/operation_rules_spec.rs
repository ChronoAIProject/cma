use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn replaced_runtime_rule(detail: &str, result: bool) -> bool {
    result == (detail@ == "bound runtime process was replaced; durable recovery is pending"@
        || detail@ == "retiring native runtime process was replaced"@)
}
pub open spec fn published_probe_rule(updated: u64, ready: u64, interval: u64, result: bool) -> bool {
    result == (interval == 0 || ready as int - updated as int >= interval as int)
}
pub open spec fn acquisition_delay_rule(sampled: bool, previous: Option<u64>, control: bool, result: u64) -> bool {
    let cap = if control { 4int } else { 30int };
    let expected = if previous.is_some() { 2 * previous.unwrap() as int } else { 2int };
    if !sampled { result == 0 }
    else { 2 <= result as int <= cap
        && (if expected <= 2 { result == 2 } else if expected >= cap { result as int == cap } else { result as int == expected }) }
}
pub open spec fn observation_progress_rule(original: (u64,u64), current: (u64,u64), result: bool) -> bool {
    result == (original.0 <= current.0 && original.1 <= current.1)
}
pub open spec fn cleanup_expiry_millis_rule(stored: i64, result: Option<u64>) -> bool {
    match result {
        None => stored < 0,
        Some(ms) => ms as int == stored as int,
    }
}
pub open spec fn cleanup_lease_rule(holder: &str, owner: &str, fence: u64, current_fence: u64, now_to_expiry: Option<Ordering>, result: bool) -> bool {
    result == (holder@ == owner@ && fence > 0 && fence == current_fence && now_to_expiry == Some(Ordering::Less))
}
pub open spec fn batch_slot_rule(error_observed: bool, active: usize, limit: usize, result: bool) -> bool {
    result == (!error_observed && active < limit)
}
pub open spec fn binding_retry_rule(attempts: u32, result: u64) -> bool {
    (attempts <= 1 && result == 30)
    || (attempts == 2 && result == 60)
    || (attempts == 3 && result == 120)
    || (attempts == 4 && result == 240)
    || (attempts >= 5 && result == 300)
}
pub open spec fn direct_retry_rule(attempts: u32, result: u64) -> bool {
    (attempts <= 1 && result == 250)
    || (attempts == 2 && result == 500)
    || (attempts == 3 && result == 1000)
    || (attempts == 4 && result == 2000)
    || (attempts >= 5 && result == 5000)
}
pub open spec fn manual_update_rule(followup: Option<&str>, queued: Option<QueuedUpdate>, active: bool, paused: bool, in_flight: bool, retained: bool, result: ManualUpdate) -> bool {
    let pending = active && followup.is_some();
    let available = !in_flight && retained;
    let manual = queued.is_some() && !queued.unwrap().started && !queued.unwrap().failed && (active || paused);
    match result {
        ManualUpdate::Schedule { target, followup: is_followup } => available && (
            (pending && is_followup && target@ == followup.unwrap()@)
            || (!pending && !is_followup && manual && target@ == queued.unwrap().target@)),
        ManualUpdate::AlreadyActiveOrOpen => (pending && !available) || (!pending && queued.is_some() && (!available || !manual)),
        ManualUpdate::None => !pending && queued.is_none(),
    }
}
pub open spec fn runtime_hold_rule(class: &str, result: RuntimeHold) -> bool {
    match result {
        RuntimeHold::Startup => class@ == "agent_runtime_startup_hold"@,
        RuntimeHold::Ledger => class@ == "agent_runtime_ledger_hold"@,
        RuntimeHold::Other => class@ != "agent_runtime_startup_hold"@ && class@ != "agent_runtime_ledger_hold"@,
    }
}
pub open spec fn ledger_hold_total_rule(previous: u64, result: u64) -> bool {
    if previous == u64::MAX { result == u64::MAX }
    else { result as int == previous as int + 1 }
}

pub open spec fn skill_locator_rule(bytes: usize, scheme: &str, host: bool, username_absent: bool, password_absent: bool, fragment_absent: bool, result: bool) -> bool {
    result == (bytes <= 2048 && scheme@ == "https"@ && host && username_absent && password_absent && fragment_absent)
}
pub open spec fn retire_binding_hold_rule(held_revision: u64, current_revision: u64, exact_owner: bool, handles: bool, volumes: bool, storage: bool, claims: bool, result: bool) -> bool {
    result == (held_revision <= current_revision && exact_owner && handles && volumes && storage && claims)
}
}

verus! {
pub open spec fn turn_custody_rule(observed: Option<&ActiveOpLease>, current: Option<&ActiveOpLease>, result: bool) -> bool {
    match (observed, current) {
        (None, None) => result,
        (Some(observed), Some(current)) => {
            let before = cma_sandbox_domain::lease::lease_facts(observed);
            let after = cma_sandbox_domain::lease::lease_facts(current);
            let original_origin = match before.3 { Some(fence) => fence, None => before.2 };
            let current_origin = match after.3 { Some(fence) => fence, None => after.2 };
            let same_custody = after.0 == before.0 && after.7 == before.7
                && after.2 == before.2 && current_origin == original_origin
                && after.4 == before.4 && after.6 == before.6 && after.5 >= before.5;
            &&& (result ==> same_custody && after.1 == before.1)
            &&& (same_custody && after.1 == before.1 ==> result)
        }
        _ => !result,
    }
}

pub open spec fn first_dispatch_rule(observed: DispatchObservation<'_>, current: DispatchObservation<'_>, result: FirstDispatch) -> bool {
    match (observed.message, current.message) {
        (None, None) => result is Keep,
        (Some(_), None) => result is Refuse,
        (None, Some((delivery, identity))) => {
            let new_queue = observed.status is Ready && current.status is Ready
                && observed.active_turn.is_none() && current.active_turn.is_none()
                && delivery is Queued && identity.attempt == 0 && identity.recovery_generation == 0
                && identity.fence_sequence == 0 && identity.turn_sequence.is_none();
            result matches FirstDispatch::ValidateNew { eligible }
                && (eligible ==> new_queue && identity.dispatch_generation == 0)
                && (new_queue && identity.dispatch_generation == 0 ==> eligible)
        }
        (Some((_, observed)), Some((_, current))) => {
            let identical = current.origin@ == observed.origin@ && current.text@ == observed.text@ && current.digest@ == observed.digest@
                && current.attempt == observed.attempt && current.recovery_generation == observed.recovery_generation
                && current.dispatch_generation == observed.dispatch_generation && current.fence_sequence == observed.fence_sequence
                && current.turn_sequence == observed.turn_sequence;
            (result is Keep || result is Refuse) && ((result is Keep) <==> identical)
        }
    }
}

pub open spec fn recovery_identity_rule(observed: RecoveryIdentity<'_>, current: RecoveryIdentity<'_>, result: bool) -> bool {
    let conversation_matches = (observed.conversation.is_none() && current.conversation.is_none())
        || (observed.conversation.is_some() && current.conversation.is_some() && observed.conversation.unwrap()@ == current.conversation.unwrap()@);
    let settings_match = match (observed.settings, current.settings) {
        (None, None) => true,
        (Some(before), Some(after)) => {
            let same_prompt = match (before.system_prompt, after.system_prompt) {
                (None, None) => true,
                (Some(before), Some(after)) => before@ == after@,
                _ => false,
            };
            before.model@ == after.model@ && before.reasoning_effort == after.reasoning_effort && same_prompt
        }
        _ => false,
    };
    let permission_matches = match (observed.settings, current.settings) {
        (Some(before), Some(after)) => before.permission_mode == after.permission_mode,
        _ => true,
    };
    let same_identity = settings_match && current.agent@ == observed.agent@ && current.owner@ == observed.owner@
        && current.created_at@ == observed.created_at@ && current.revision >= observed.revision
        && current.last_seq >= observed.last_seq && conversation_matches && current.runtime_generation == observed.runtime_generation
        && current.active_turn == observed.active_turn && current.operation_fence == observed.operation_fence;
    &&& (result ==> same_identity && permission_matches)
    &&& (same_identity && permission_matches ==> result)
}
}

verus! {
pub open spec fn runtime_protection_rule(sandbox: bool, handle: bool, result: bool) -> bool {
    !result == (!sandbox && !handle)
}

pub open spec fn home_protection_rule(sandbox: bool, volume: bool, storage: bool, claim: bool, result: bool) -> bool {
    !result == (!sandbox && !volume && !storage && !claim)
}

pub open spec fn claim_protection_rule(sandbox: bool, volume: bool, claim: bool, result: bool) -> bool {
    !result == (!sandbox && !volume && !claim)
}

pub open spec fn cleanup_operation_rule(status: CleanupAction, lease: Option<(bool, CleanupAction)>, result: bool) -> bool {
    result == (lease.is_some() && lease.unwrap().0 && ((status is Stop && lease.unwrap().1 is Stop) || (status is Delete && lease.unwrap().1 is Delete)))
}
}

verus! {
pub open spec fn binding_alias_contains(aliases: Seq<&str>, id: &str) -> bool {
    exists|i: int| 0 <= i < aliases.len() && (#[trigger] aliases[i])@ == id@
}
pub open spec fn binding_alias_member_rule(aliases: &[&str], id: &str, result: bool) -> bool {
    result <==> binding_alias_contains(aliases@, id)
}
pub open spec fn binding_alias_subset_rule(held: &[&str], current: &[&str], result: bool) -> bool {
    result <==> forall|i: int| 0 <= i < held@.len() ==> binding_alias_contains(current@, #[trigger] held@[i])
}

pub open spec fn startup_batch_limit_rule(limit: usize, result: bool) -> bool {
    result <==> limit > 0
}

pub open spec fn startup_batch_started_rule(
    started: usize, peak: usize, active: usize, result: Option<(usize, usize)>,
) -> bool {
    match result {
        None => started == usize::MAX,
        Some((new_started, new_peak)) => new_started as int == started as int + 1
            && new_peak >= peak && new_peak >= active && (new_peak == peak || new_peak == active),
    }
}

pub open spec fn startup_batch_settled_rule<E>(
    settled: usize, deferred: usize, first_error: Option<E>, outcome: Result<bool, E>,
    result: Option<StartupBatchSettlement<E>>,
) -> bool {
    let deferred_outcome = outcome == Ok(false);
    match result {
        None => settled == usize::MAX || (deferred_outcome && deferred == usize::MAX),
        Some(report) => report.settled as int == settled as int + 1
            && report.deferred as int == deferred as int + if deferred_outcome { 1int } else { 0int }
            && report.succeeded == (outcome == Ok(true))
            && report.error == (match (first_error, outcome) {
                (Some(first), _) => Some(first),
                (None, Err(error)) => Some(error),
                (None, Ok(_)) => None,
            }),
    }
}

pub open spec fn startup_batch_prefix_rule(succeeded: &[bool], result: usize) -> bool {
    result <= succeeded@.len()
        && (result == succeeded@.len() || !succeeded@[result as int])
        && (forall|i: int| 0 <= i < result ==> #[trigger] succeeded@[i])
}

pub open spec fn direct_update_attempt_rule(previous: u32, announced: bool, result: (u32, bool)) -> bool {
    result.1 != announced
    && (if previous == u32::MAX { result.0 == u32::MAX } else { result.0 as int == previous as int + 1 })
}
pub open spec fn direct_update_deadline_rule(elapsed: u128, previous: Option<u128>, result: Option<u64>) -> bool {
    match result {
        None => previous.is_none(),
        Some(selected) => previous.is_some() && {
            let budget = if elapsed >= 60_000_000_000u128 { 0int } else { 60_000_000_000int - elapsed as int };
            let earlier = previous.unwrap() as int;
            selected as int <= budget && selected as int <= earlier
                && (selected as int == budget || selected as int == earlier)
        },
    }
}

pub open spec fn direct_ready_winner(elapsed: Seq<Option<u128>>, seen: int, choice: int, age: u128) -> bool {
    elapsed[choice] == Some(age)
    && forall|i: int| 0 <= i < seen && (#[trigger] elapsed[i]).is_some()
        ==> (elapsed[i].unwrap() <= age && (elapsed[i].unwrap() == age ==> choice <= i))
}

pub open spec fn direct_ready_index_rule(elapsed: &[Option<u128>], result: Option<usize>) -> bool {
    match result {
        None => forall|i: int| 0 <= i < elapsed@.len() ==> (#[trigger] elapsed@[i]).is_none(),
        Some(choice) => choice < elapsed@.len() && elapsed@[choice as int].is_some()
            && direct_ready_winner(elapsed@, elapsed@.len() as int, choice as int, elapsed@[choice as int].unwrap()),
    }
}

pub open spec fn direct_queue_ingest_rule(existing: Option<i128>, size: usize, result: DirectQueueIngest) -> bool {
    match result {
        DirectQueueIngest::Keep => existing.is_some() && existing.unwrap() <= 0,
        DirectQueueIngest::Wake => existing.is_some() && existing.unwrap() > 0,
        DirectQueueIngest::Insert { budget_ns } => existing.is_none() && size < 1024 && budget_ns == 60_000_000_000,
        DirectQueueIngest::Full => existing.is_none() && size >= 1024,
    }
}
pub open spec fn direct_wakeup_index_rule(times: &[i128], result: Option<usize>) -> bool {
    match result {
        None => times@.len() == 0,
        Some(choice) => choice < times@.len()
            && (forall|i: int| 0 <= i < times@.len()
                ==> (#[trigger] times@[i]) >= times@[choice as int]
                    && (times@[i] == times@[choice as int] ==> choice <= i)),
    }
}
pub open spec fn direct_timer_coordinate_rule(seconds: u64, nanos: u32, future: bool, result: i128) -> bool {
    let magnitude = seconds as int * 1_000_000_000 + nanos as int;
    result as int == if future { magnitude } else { -magnitude }
}
pub open spec fn direct_queue_finish_rule(
    entry: DirectQueueProgress, retry: Option<i128>, existing: Option<DirectQueueProgress>,
    size: usize, result: DirectQueueFinish,
) -> bool {
    let timely = retry.is_some() && retry.unwrap() < entry.deadline;
    match result {
        DirectQueueFinish::Ignore => retry.is_none(),
        DirectQueueFinish::Expired => retry.is_some() && !timely,
        DirectQueueFinish::Full => timely && existing.is_none() && size >= 1024,
        DirectQueueFinish::Insert => timely && existing.is_none() && size < 1024,
        DirectQueueFinish::Merge { attempts, announced, keep_deadline, keep_wake } => timely
            && existing.is_some() && {
                let current = existing.unwrap();
                attempts >= current.attempts && attempts >= entry.attempts
                    && (attempts == current.attempts || attempts == entry.attempts)
                    && announced == (current.announced || entry.announced)
                    && keep_deadline == (current.deadline <= entry.deadline)
                    && keep_wake == (current.wake <= retry.unwrap())
            },
    }
}

pub open spec fn binding_retirement_aliases_rule(
    id: &str, held_revision: u64, current_revision: u64,
    held: BindingAliases<'_>, current: BindingAliases<'_>, result: bool,
) -> bool {
    result <==> held_revision <= current_revision
        && (forall|i: int| 0 <= i < held.ids@.len() ==> (#[trigger] held.ids@[i])@ == id@)
        && (forall|i: int| 0 <= i < held.handles@.len() ==> binding_alias_contains(current.handles@, #[trigger] held.handles@[i]))
        && (forall|i: int| 0 <= i < held.volumes@.len() ==> binding_alias_contains(current.volumes@, #[trigger] held.volumes@[i]))
        && (forall|i: int| 0 <= i < held.storage_generations@.len() ==> binding_alias_contains(current.storage_generations@, #[trigger] held.storage_generations@[i]))
        && (forall|i: int| 0 <= i < held.claims@.len() ==> binding_alias_contains(current.claims@, #[trigger] held.claims@[i]))
}

pub open spec fn binding_hold_rejects(
    hold: BindingHoldIdentity<'_>, id: &str, manual_update: bool,
) -> bool {
    binding_alias_contains(hold.ids@, id)
        && (hold.key@ != id@ || if manual_update {
            hold.reason@ != "raced"@ || !hold.revision_churn
        } else {
            exists|j: int| 0 <= j < hold.ids@.len() && (#[trigger] hold.ids@[j])@ != id@
        })
}
pub open spec fn binding_only_own_hold_rule(
    holds: &[BindingHoldIdentity<'_>], id: &str, manual_update: bool, result: bool,
) -> bool {
    result <==> (exists|i: int| 0 <= i < holds@.len()
        && binding_alias_contains((#[trigger] holds@[i]).ids@, id))
        && (forall|i: int| 0 <= i < holds@.len()
            ==> !binding_hold_rejects(#[trigger] holds@[i], id, manual_update))
}

pub open spec fn binding_runtime_alias_prefix<'a>(
    handles: Seq<&str>, observed: Seq<(&str, &'a str)>, end: int,
) -> Seq<&'a str>
    decreases end,
{
    if end <= 0 {
        Seq::empty()
    } else {
        let row = observed[end - 1];
        let previous = binding_runtime_alias_prefix(handles, observed, end - 1);
        if binding_alias_contains(handles, row.0) { previous.push(row.1) } else { previous }
    }
}

pub open spec fn binding_runtime_alias_selection_rule<'a>(
    handles: &[&str], observed: &[(&str, &'a str)], result: Vec<&'a str>,
) -> bool {
    result@ == binding_runtime_alias_prefix(handles@, observed@, observed@.len() as int)
}

pub open spec fn binding_authority_home_aliases<'a>(
    home: BindingAuthorityHome<'a>,
) -> Seq<BindingAuthorityAlias<'a>> {
    let volume = seq![BindingAuthorityAlias::Sandbox(home.sandbox), BindingAuthorityAlias::Home(home.volume)];
    let receipt = match home.receipt {
        None => Seq::empty(),
        Some((generation, claim)) => seq![BindingAuthorityAlias::StorageGeneration(generation)]
            + match claim {
                None => Seq::empty(),
                Some(uid) => seq![BindingAuthorityAlias::Claim(uid)],
            },
    };
    let assigned = match home.assigned_claim {
        None => Seq::empty(),
        Some(uid) => seq![BindingAuthorityAlias::Claim(uid)],
    };
    volume + receipt + assigned
}

pub open spec fn binding_authority_home_rule<'a>(
    before: Seq<BindingAuthorityAlias<'a>>, home: BindingAuthorityHome<'a>,
    result: Seq<BindingAuthorityAlias<'a>>,
) -> bool {
    result == before + binding_authority_home_aliases(home)
}

pub open spec fn binding_authority_head<'a>(
    sandbox: BindingAuthoritySandbox<'a>,
) -> Seq<BindingAuthorityAlias<'a>> {
    seq![BindingAuthorityAlias::Sandbox(sandbox.sandbox)]
        + match sandbox.runtime {
            None => Seq::empty(),
            Some(handle) => seq![BindingAuthorityAlias::Runtime(handle)],
        }
        + match sandbox.suspended_runtime {
            None => Seq::empty(),
            Some(handle) => seq![BindingAuthorityAlias::Runtime(handle)],
        }
        + match sandbox.home {
            None => Seq::empty(),
            Some(home) => binding_authority_home_aliases(home),
        }
}

pub open spec fn binding_authority_homes<'a>(
    homes: Seq<BindingAuthorityHome<'a>>, end: int,
) -> Seq<BindingAuthorityAlias<'a>>
    decreases end,
{
    if end <= 0 { Seq::empty() }
    else { binding_authority_homes(homes, end - 1) + binding_authority_home_aliases(homes[end - 1]) }
}

pub open spec fn binding_authority_sandbox_rule<'a>(
    before: Seq<BindingAuthorityAlias<'a>>, sandbox: BindingAuthoritySandbox<'a>,
    result: Seq<BindingAuthorityAlias<'a>>,
) -> bool {
    result == before + binding_authority_head(sandbox)
        + binding_authority_homes(sandbox.superseded@, sandbox.superseded@.len() as int)
}

pub open spec fn binding_authority_sequence<'a>(
    sandboxes: Seq<BindingAuthoritySandbox<'a>>, end: int,
) -> Seq<BindingAuthorityAlias<'a>>
    decreases end,
{
    if end <= 0 { Seq::empty() }
    else {
        let current = sandboxes[end - 1];
        binding_authority_sequence(sandboxes, end - 1)
            + binding_authority_head(current)
            + binding_authority_homes(current.superseded@, current.superseded@.len() as int)
    }
}

pub open spec fn binding_authority_population_rule<'a>(
    sandboxes: &[BindingAuthoritySandbox<'a>], result: Vec<BindingAuthorityAlias<'a>>,
) -> bool {
    result@ == binding_authority_sequence(sandboxes@, sandboxes@.len() as int)
}

pub open spec fn binding_existing_hold_rule(keys: &[&str], sandbox: &str, result: Option<usize>) -> bool {
    match result {
        Some(index) => index < keys@.len() && keys@[index as int]@ == sandbox@
            && forall|i: int| 0 <= i < index ==> (#[trigger] keys@[i])@ != sandbox@,
        None => forall|i: int| 0 <= i < keys@.len() ==> (#[trigger] keys@[i])@ != sandbox@,
    }
}

pub open spec fn binding_hold_begin_rule(previous: BindingHoldProgress, observed: u64, elapsed: Option<u128>, transition: (BindingHoldProgress, bool)) -> bool {
    let (result, admitted) = transition;
    admitted == elapsed.is_some()
    && result.revision >= previous.revision && result.revision >= observed
    && (result.revision == previous.revision || result.revision == observed)
    && (if admitted {
        result.attempts as int == (if previous.attempts == u32::MAX { u32::MAX as int } else { previous.attempts as int + 1 })
        && !result.churn
        && result.retrying.is_some() == previous.retrying.is_some()
        && (result.retrying.is_some() ==> result.retrying.unwrap())
    } else {
        result.attempts == previous.attempts && result.churn == previous.churn && result.retrying == previous.retrying
    })
}

pub open spec fn binding_hold_failure_rule(
    attempts: u32, reason: &str, churn: bool, first_held: Option<bool>, result: BindingHoldFailure<'_>,
) -> bool {
    binding_retry_rule(attempts, result.delay_seconds) && result.reason@ == reason@
    && result.churn == churn && result.diagnostics.is_some() == first_held.is_some()
    && (first_held.is_some() ==> result.diagnostics.unwrap().0 != first_held.unwrap() && !result.diagnostics.unwrap().1)
}

pub open spec fn binding_attempt_effect_rule(
    finish: BindingAttemptFinish, result: BindingAttemptEffect,
) -> bool {
    match result {
        BindingAttemptEffect::Remove => finish is Complete,
        BindingAttemptEffect::None => finish == (BindingAttemptFinish::Drop { completed: true }),
        BindingAttemptEffect::Keep { reason, churn, mark_unavailable } => match finish {
            BindingAttemptFinish::Complete | BindingAttemptFinish::Drop { completed: true } => false,
            BindingAttemptFinish::Raced => reason@ == "raced"@ && !churn && !mark_unavailable,
            BindingAttemptFinish::RevisionRaced => reason@ == "raced"@ && churn && !mark_unavailable,
            BindingAttemptFinish::Refused => reason@ == "refused"@ && !churn && !mark_unavailable,
            BindingAttemptFinish::Unavailable => reason@ == "unavailable"@ && !churn && mark_unavailable,
            BindingAttemptFinish::Drop { completed: false } => reason@ == "cancelled"@ && !churn && !mark_unavailable,
        },
    }
}

pub open spec fn binding_diagnostic_owner_rule(owner: &str, result: bool) -> bool {
    result <==> owner.spec_bytes().len() <= 512
        && crate::reconciliation_startup_targets::rules::startup_alias_valid(owner)
}

pub open spec fn binding_hold_sample_window_rule(count: usize, result: (usize, bool)) -> bool {
    result.0 <= count && result.0 <= 64
        && (result.0 == count || result.0 == 64)
        && result.1 == (count > 64)
}

pub open spec fn binding_sample_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= scalar as u32 <= 159
}

pub open spec fn binding_sample_valid_id(id: &str) -> bool {
    0 < id.spec_bytes().len() <= 256
        && forall|i: int| 0 <= i < id@.len() ==> !binding_sample_control(#[trigger] id@[i])
}

pub open spec fn binding_hold_sample_decision_rule(
    id: &str, reason: &str, diagnostic: Option<BindingHoldSampleFacts>,
    result: BindingHoldSampleDecision,
) -> bool {
    let sampled = diagnostic.is_some() && diagnostic.unwrap().first_seen;
    let eligible = sampled && diagnostic.unwrap().owner_present && binding_sample_valid_id(id);
    match result {
        BindingHoldSampleDecision::Omit => !sampled,
        BindingHoldSampleDecision::Truncated => sampled && (!eligible
            || crate::retry_rules::hold_sample_reason_rule(reason, None)),
        BindingHoldSampleDecision::Include(entry) => eligible
            && crate::retry_rules::hold_sample_reason_rule(reason, Some(entry.reason))
            && entry.retrying == diagnostic.unwrap().retrying
            && entry.adapter_unavailable == diagnostic.unwrap().adapter_unavailable,
    }
}

pub open spec fn binding_sample_prefix(
    decisions: Seq<BindingHoldSampleDecision>, end: int,
) -> (Seq<(usize, BindingHoldSampleEntry)>, bool)
    decreases end,
{
    if end <= 0 {
        (Seq::empty(), false)
    } else {
        let previous = binding_sample_prefix(decisions, end - 1);
        match decisions[end - 1] {
            BindingHoldSampleDecision::Omit => previous,
            BindingHoldSampleDecision::Truncated => (previous.0, true),
            BindingHoldSampleDecision::Include(entry) => (previous.0.push(((end - 1) as usize, entry)), previous.1),
        }
    }
}

pub open spec fn binding_hold_sample_selection_rule(
    decisions: &[BindingHoldSampleDecision], input_truncated: bool,
    result: (Vec<(usize, BindingHoldSampleEntry)>, bool),
) -> bool {
    let full = binding_sample_prefix(decisions@, decisions@.len() as int);
    result.0@ == full.0 && result.1 == (input_truncated || full.1)
}

pub open spec fn binding_hold_reason_prefix(reasons: Seq<&str>, reason: Seq<char>, end: int) -> int
    decreases end,
{
    if end <= 0 {
        0
    } else {
        binding_hold_reason_prefix(reasons, reason, end - 1)
            + if reasons[end - 1]@ == reason { 1int } else { 0int }
    }
}

pub open spec fn binding_hold_reason_count_rule(
    reasons: &[&str], reason: &str, result: Option<usize>,
) -> bool {
    let count = binding_hold_reason_prefix(reasons@, reason@, reasons@.len() as int);
    match result {
        None => count == 0,
        Some(observed) => observed > 0 && observed as int == count,
    }
}

pub open spec fn binding_hold_report_order() -> Seq<&'static str> {
    seq!["cancelled", "raced", "deadline", "unavailable", "corrupt", "conflict", "refused"]
}

pub open spec fn binding_hold_reason_report_rule(
    reasons: &[&str], result: [(&'static str, Option<usize>); 7],
) -> bool {
    let order = binding_hold_report_order();
    forall|i: int| 0 <= i < 7 ==> {
        let row = #[trigger] result@[i];
        row.0@ == order[i]@
            && binding_hold_reason_count_rule(reasons, order[i], row.1)
    }
}

pub open spec fn binding_hold_gauge_report_rule(
    configured: Option<bool>, fallback: bool, total: usize, result: (u8, Option<usize>),
) -> bool {
    let enabled = match configured { Some(value) => value, None => fallback };
    (result.0 == 1 && result.1 == Some(total) && enabled)
        || (result.0 == 0 && result.1.is_none() && !enabled)
}

pub open spec fn binding_hold_sample_time_rule<D>(retrying: bool, delay: D, result: BindingHoldSampleTime<D>) -> bool {
    match result {
        BindingHoldSampleTime::Retrying => retrying,
        BindingHoldSampleTime::Deferred(observed) => !retrying && observed == delay,
    }
}

pub open spec fn local_attempt_identity_rule(process: u32, sequence: u64, result: u128) -> bool {
    result as int / 18446744073709551616int == process as int
    && result as int % 18446744073709551616int == sequence as int
}
pub open spec fn lifecycle_continuation_rule(index: u8, result: u8) -> bool {
    result <= 6 && result <= index && (result == 6 || result == index)
}
pub open spec fn diagnostic_key_prefix_rule(key: &[u8], result: Option<&[u8]>) -> bool {
    match result {
        None => key@.len() < 32,
        Some(prefix) => key@.len() >= 32 && prefix@ =~= key@.take(32),
    }
}

pub open spec fn lifecycle_elapsed_ms_rule(milliseconds: u128, result: u64) -> bool {
    result as int <= milliseconds as int
        && (result as int == milliseconds as int || result == u64::MAX)
}

pub open spec fn binding_reference_matches(
    aliases: BindingAliases<'_>, request: BindingProtectionRequest<'_>,
) -> bool {
    match request {
        BindingProtectionRequest::Runtime { sandbox, handle } =>
            binding_alias_contains(aliases.ids@, sandbox)
                || binding_alias_contains(aliases.handles@, handle),
        BindingProtectionRequest::Home { sandbox, volume, storage_generation, claim } =>
            binding_alias_contains(aliases.ids@, sandbox)
                || binding_alias_contains(aliases.volumes@, volume)
                || binding_alias_contains(aliases.storage_generations@, storage_generation)
                || (claim.is_some() && binding_alias_contains(aliases.claims@, claim.unwrap())),
        BindingProtectionRequest::Claim { sandbox, volume, claim } =>
            binding_alias_contains(aliases.ids@, sandbox)
                || binding_alias_contains(aliases.volumes@, volume)
                || binding_alias_contains(aliases.claims@, claim),
    }
}

pub open spec fn binding_reference_match_rule(
    aliases: BindingAliases<'_>, request: BindingProtectionRequest<'_>, result: bool,
) -> bool {
    result == binding_reference_matches(aliases, request)
}

pub open spec fn binding_reference_protection_rule(
    holds: &[BindingAliases<'_>], request: BindingProtectionRequest<'_>, result: bool,
) -> bool {
    result <==> exists|index: int| 0 <= index < holds@.len()
        && binding_reference_matches(#[trigger] holds@[index], request)
}
}

verus! {
pub open spec fn pending_home_budget_rule(elapsed: Option<u64>, budget: Option<u64>) -> bool {
    let deferred = elapsed.is_some() && elapsed.unwrap() < 300;
    (deferred && budget.is_none()) || (!deferred && budget == Some(5))
}

pub open spec fn scheduler_elapsed_ms_rule(milliseconds: u128, result: u64) -> bool {
    result as int == milliseconds as int % 18446744073709551616int
}
}
