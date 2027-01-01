use crate::outbox_credential_rules::credential_watch_backoff_rule;
use crate::outbox_late_mint_state::{closed_target, LateMintTargetStatus};
use cma_auth::rules::provider_key_id_rule;
use cma_types::content_digest::order::ordered_permutation;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn patrol_configured_settlement_rule(enabled: bool, settlement: CredentialSettlement) -> bool {
    enabled <==> settlement is Receipts
}

pub open spec fn patrol_direct_effects_rule<T>(
    configured: Option<(CredentialSettlement, &T)>, selected: Option<&T>,
) -> bool {
    match selected {
        Some(effects) => configured == Some((CredentialSettlement::DirectRevocation, effects)),
        None => !(configured is Some && configured.unwrap().0 is DirectRevocation),
    }
}

pub open spec fn lease_millis(observed: i64, deadline: i64) -> int {
    if deadline <= observed { 0 }
    else if (deadline as int) - observed > i64::MAX { i64::MAX as int }
    else { (deadline as int) - observed }
}

pub open spec fn late_mint_budget_rule(
    observed: i64, deadline: i64, configured_nanos: u128, budget: PatrolBudget,
) -> bool {
    let available = lease_millis(observed, deadline);
    let fits = available * 1000000 <= configured_nanos as int;
    match budget {
        PatrolBudget::Configured => !fits,
        PatrolBudget::LeaseMillis(millis) => fits && millis as int == available,
    }
}

pub open spec fn late_mint_delay_rule(supplied: Option<i64>, attempts: u64, delay: i64) -> bool {
    if supplied is Some { supplied == Some(delay) } else { credential_watch_backoff_rule(attempts, delay) }
}

pub open spec fn late_mint_closure_rule(targets: &[LateMintWatchTargetState], closure: PatrolClosure) -> bool {
    let closed = forall|i: int| 0 <= i < targets@.len() ==> closed_target(#[trigger] targets@[i]);
    let revoked = exists|i: int| 0 <= i < targets@.len() && (#[trigger] targets@[i]).revoked_key_ids@.len() > 0;
    match closure {
        PatrolClosure::Open => !closed,
        PatrolClosure::Exhausted => closed && !revoked,
        PatrolClosure::Revoked => closed && revoked,
    }
}

pub open spec fn bounded_clock(at: int) -> int {
    if at < i64::MIN { i64::MIN as int }
    else if at > i64::MAX { i64::MAX as int }
    else { at }
}

pub open spec fn earlier(left: int, right: int) -> int { if left < right { left } else { right } }
pub open spec fn later(left: int, right: int) -> int { if left < right { right } else { left } }

pub open spec fn late_mint_publication_rule(
    progress: PatrolProgress, finished: i64, delay: i64, expires: i64, action: PatrolPublication,
) -> bool {
    let ordinary_due = bounded_clock((finished as int) + delay);
    let floor = bounded_clock((finished as int) + 1);
    match (progress, action) {
        (PatrolProgress::Scanned { closure: PatrolClosure::Exhausted, pre_read }, PatrolPublication::Exhausted { at })
        | (PatrolProgress::Scanned { closure: PatrolClosure::Revoked, pre_read }, PatrolPublication::Revoked { at }) =>
            at as int == later(finished as int, pre_read as int),
        (PatrolProgress::Scanned { closure: PatrolClosure::Open, .. }, PatrolPublication::RescheduleEmpty { due }) =>
            due as int == later(earlier(ordinary_due, expires as int), floor),
        (PatrolProgress::GrantUnavailable, PatrolPublication::RescheduleGrant { due })
        | (PatrolProgress::StepFailed, PatrolPublication::RescheduleFailure { due }) =>
            due as int == later(ordinary_due, floor),
        (PatrolProgress::CustodyLost, PatrolPublication::Hold) => true,
        _ => false,
    }
}


pub open spec fn patrol_target_admission_rule(
    status: LateMintTargetStatus, provider: &str, expected: &str, mint: &str,
    admission: PatrolTargetAdmission,
) -> bool {
    let qualified = provider@ == expected@
        && mint@ != "."@ && mint@ != ".."@
        && provider_key_id_rule(mint.spec_bytes());
    match admission {
        PatrolTargetAdmission::Skip => !(status is Active),
        PatrolTargetAdmission::Refuse => status is Active && !qualified,
        PatrolTargetAdmission::Inspect => status is Active && qualified,
    }
}

pub open spec fn patrol_inventory_selection<'a>(
    rows: Seq<(&str, &'a str)>, mint: &str, scanned: int,
    selected: Seq<&'a str>, positions: Seq<int>,
) -> bool {
    &&& selected.len() == positions.len()
    &&& forall|i: int| 0 <= i < positions.len() ==>
        0 <= #[trigger] positions[i] < scanned
            && rows[positions[i]].0@ == mint@
            && selected[i] == rows[positions[i]].1
    &&& forall|i: int, j: int| 0 <= i < j < positions.len() ==> positions[i] < positions[j]
    &&& forall|i: int| 0 <= i < scanned && (#[trigger] rows[i]).0@ == mint@
        ==> positions.contains(i)
}

pub open spec fn patrol_inventory_keys_rule<'a>(
    rows: &[(&str, &'a str)], mint: &str, selected: Vec<&'a str>,
) -> bool {
    &&& (selected@.len() > 0 <==> (exists|i: int| 0 <= i < rows@.len()
        && (#[trigger] rows@[i]).0@ == mint@))
    &&& exists|positions: Seq<int>|
        patrol_inventory_selection(rows@, mint, rows@.len() as int, selected@, positions)
}

pub open spec fn patrol_keys_changed_rule(previous: &[String], present: &[String], changed: bool) -> bool {
    changed <==> (previous@.len() != present@.len()
        || exists|i: int| 0 <= i < previous@.len() && i < present@.len()
            && (#[trigger] previous@[i])@ != (#[trigger] present@[i])@)
}

pub open spec fn patrol_observed_target_rule(
    observed: usize, revoked: usize, read_at: i64, horizon: i64, result: ObservedPatrolTarget,
) -> bool {
    match result {
        ObservedPatrolTarget::Revoke => observed != 0,
        ObservedPatrolTarget::Revoked => observed == 0 && revoked != 0,
        ObservedPatrolTarget::Exhausted => observed == 0 && revoked == 0 && read_at >= horizon,
        ObservedPatrolTarget::Open => observed == 0 && revoked == 0 && read_at < horizon,
    }
}

pub open spec fn patrol_confirmed_revocation_rule(remaining: usize, inventory_failed: bool, closed: bool) -> bool {
    closed <==> (remaining == 0 && !inventory_failed)
}


pub open spec fn patrol_fault_rule<E>(
    fault: WatchStepError<E>, reauthorization: E, report: (PatrolProgress, Option<E>),
) -> bool {
    match report {
        (PatrolProgress::GrantUnavailable, Some(error)) =>
            fault is GrantUnavailable && error == reauthorization,
        (PatrolProgress::StepFailed, Some(error)) =>
            fault == WatchStepError::Transient(error),
        (PatrolProgress::CustodyLost, None) => fault is CustodyLost,
        _ => false,
    }
}

pub open spec fn patrol_credential_failure_rule(
    failure: CredentialFailure, mapped: WatchStepError<AttemptError>,
) -> bool {
    match mapped {
        WatchStepError::GrantUnavailable =>
            failure == CredentialFailure::Retry(AttemptError::ReauthorizationRequired),
        WatchStepError::CustodyLost => failure is CustodyLost,
        WatchStepError::Transient(error) =>
            failure == CredentialFailure::Permanent(error)
                || (failure == CredentialFailure::Retry(error) && !(error is ReauthorizationRequired)),
    }
}

pub open spec fn patrol_key_runs<'a>(rows: Seq<(&'a str, ())>, end: int) -> Seq<&'a str>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else if end == 1 || rows[end - 2].0@ != rows[end - 1].0@ {
        patrol_key_runs(rows, end - 1).push(rows[end - 1].0)
    } else {
        patrol_key_runs(rows, end - 1)
    }
}

pub open spec fn patrol_normalized_keys_rule<'a>(
    original: Vec<(&'a str, ())>, selected: Vec<&'a str>,
) -> bool {
    exists|sorted: Seq<(&'a str, ())>| ordered_permutation(original@, sorted)
        && selected@ == patrol_key_runs(sorted, sorted.len() as int)
}

}
