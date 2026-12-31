use cma_types::content_digest::order::lex_less;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn maintenance_candidate_phase_rule(remaining: usize, phase: Phase) -> bool {
    &&& (phase is Candidates) <==> remaining == 0
    &&& (phase is Profiles) <==> remaining > 0
}

pub open spec fn maintenance_hold_allows_rule(held: bool, manual: bool, own_only: bool, allowed: bool) -> bool {
    !allowed <==> held && !manual && !own_only
}

pub open spec fn maintenance_try_inactivity_rule(consumed: bool, keep: bool) -> bool {
    keep != consumed
}

pub open spec fn maintenance_profile_route_rule(
    held: bool, manual: bool, own_only: bool, route: MaintenanceProfileRoute,
) -> bool {
    &&& (route is Reconcile) <==> !held
    &&& (route is ManualUpdate) <==> held && (manual || own_only)
    &&& (route is Skip) <==> held && !manual && !own_only
}

pub open spec fn maintenance_pause_rule(stop: bool, threshold: Option<u64>, pause: MaintenancePause) -> bool {
    match pause {
        MaintenancePause::Disabled => !stop && threshold is None,
        MaintenancePause::SpendStop => stop,
        MaintenancePause::Inactivity(seconds) => !stop && threshold == Some(seconds),
    }
}

pub open spec fn maintenance_conflict_retry_rule(attempt: usize, retry: bool) -> bool {
    !retry <==> attempt >= 3
}

pub open spec fn maintenance_inactivity_threshold_rule(enabled: bool, threshold: u64, selected: Option<u64>) -> bool {
    &&& selected.is_some() <==> enabled
    &&& (selected matches Some(seconds) ==> seconds == threshold)
}

pub open spec fn maintenance_row_advances(previous: Option<&str>, ids: Seq<&str>, index: int) -> bool {
    let prior = if index == 0 { previous } else { Some(ids[index - 1]) };
    match prior {
        None => true,
        Some(prior) => lex_less(prior.spec_bytes(), ids[index].spec_bytes()),
    }
}

pub open spec fn maintenance_page_rule(
    previous: Option<&str>, ids: &[&str], limit: u16, next: Option<&str>,
    result: Result<(), MaintenancePageRefusal>,
) -> bool {
    let unordered = exists|index: int| 0 <= index < ids@.len()
        && !#[trigger] maintenance_row_advances(previous, ids@, index);
    let continuation = ids@.len() <= limit as int
        && (next is None || (ids@.len() > 0 && ids@.last()@ == next.unwrap()@));
    match result {
        Ok(_) => !unordered && continuation,
        Err(MaintenancePageRefusal::Unordered) => unordered,
        Err(MaintenancePageRefusal::InvalidContinuation) => !unordered && !continuation,
    }
}

pub open spec fn maintenance_read_disposition_rule<T>(
    observed: MaintenanceRead<T>, result: Result<T, bool>,
) -> bool {
    match result {
        Ok(original) => observed == MaintenanceRead::Present(original),
        Err(consumed) => (consumed && observed is Quarantined) || (!consumed && observed is Missing),
    }
}

pub open spec fn maintenance_update_phase_rule(spend_stop: bool, phase: Phase) -> bool {
    (phase is IdlePause && spend_stop) || (phase is ManualUpdate && !spend_stop)
}

}
