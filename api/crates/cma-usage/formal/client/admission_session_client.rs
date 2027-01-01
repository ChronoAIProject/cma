use cma_sandbox_domain::status::AgentStatus;
use cma_usage::admission::{AdmissionCause, AdmissionCeilings, ExistingReserve};
use cma_usage::admission_session_rules::*;
use vstd::prelude::*;

verus! {

fn check_session_admission() {
    let ceilings = AdmissionCeilings {
        registrations: None, retained_homes: None, active_sessions: Some(2),
        owner_active_sessions: Some(1),
        existing_reserve: ExistingReserve { retained_homes: None, active_sessions: Some(1) },
    };
    let bounds = Ok(ceilings);
    let fresh = session_admission(false, AgentStatus::Ready, &bounds, AdmissionCause::Fresh, false);
    let existing = session_admission(false, AgentStatus::Ready, &bounds, AdmissionCause::Fresh, true);
    let unreadable = Err(());
    let refused = session_admission(false, AgentStatus::Ready, &unreadable, AdmissionCause::Fresh, false);
    let continued = session_admission(false, AgentStatus::Ready, &unreadable, AdmissionCause::Continuation, false);
    let active = session_admission(true, AgentStatus::Ready, &unreadable, AdmissionCause::Fresh, false);
    let waiting = session_admission(false, AgentStatus::WaitingApproval, &unreadable, AdmissionCause::Fresh, false);
    assert(fresh matches SessionAdmission::Check {ceilings, read_public_cohort} && read_public_cohort && ceilings.active_sessions == Some(2) && ceilings.owner_active_sessions == Some(1)); // checks session_admission_rule as session_admission with check_session_admission in admission_session::fresh_idle_sessions_read_the_public_cohort_only_when_needed
    assert(existing matches SessionAdmission::Check {read_public_cohort, ..} && !read_public_cohort);
    assert(refused is Refuse && continued is Allow && active is Allow && waiting is Allow);
}

fn check_session_count_step() {
    let global = session_count_step(Some(1), None);
    let owner = session_count_step(Some(2), Some("owner"));
    let zero = session_count_step(Some(0), None);
    let unset = session_count_step(None, None);
    assert(global matches SessionCount::Query {owner, index, limit} && owner.is_none() && index@ == "agents_live_connections"@ && limit == 1); // checks session_count_step_rule as session_count_step with check_session_count_step in admission_session::only_positive_limits_issue_counts
    assert(owner matches SessionCount::Query {owner, index, limit} && owner == Some("owner") && index@ == "agents_owner_status_updated"@ && limit == 2);
    assert(zero is Refuse && unset is Skip);
}

fn check_session_count_plan() {
    let bounds = AdmissionCeilings {
        registrations: None, retained_homes: None, active_sessions: Some(2),
        owner_active_sessions: Some(3),
        existing_reserve: ExistingReserve { retained_homes: None, active_sessions: Some(2) },
    };
    let plan = session_count_plan(&bounds, "owner", true);
    let ordinary = session_count_plan(&bounds, "owner", false);
    assert(plan@[0] is Refuse); // checks session_count_plan_rule as session_count_plan with check_session_count_plan in admission_session::global_reserve_refusal_precedes_the_unchanged_owner_count
    assert(plan@[1] matches SessionCount::Query {owner, index, limit} && owner == Some("owner") && index@ == "agents_owner_status_updated"@ && limit == 3);
    assert(ordinary@[0] matches SessionCount::Query {owner, limit, ..} && owner.is_none() && limit == 2);
}

}
