verus! {

pub open spec fn approval_expiry_result(
    authority: Option<&[u8]>, expiry: Option<u64>, now: u64, policy_revision: u64, expected_policy: u64,
    has_grant: bool, has_replay_principal: bool, route: ApprovalBearerRoute,
) -> bool {
    let ordinary = match authority {
        None => true,
        Some(id) => id@.len() > 9
            && seq![112u8, 101u8, 114u8, 115u8, 111u8, 110u8, 97u8, 108u8, 58u8].is_prefix_of(id@),
    };
    let api = match authority {
        None => false,
        Some(id) => seq![111u8, 119u8, 110u8, 101u8, 114u8, 45u8, 97u8, 112u8, 105u8, 58u8].is_prefix_of(id@),
    };
    let valid = api && expiry.is_some() && expiry != Some(0u64)
        && policy_revision == expected_policy && !has_grant && !has_replay_principal;
    &&& (route == ApprovalBearerRoute::Ordinary) == ordinary
    &&& (route == ApprovalBearerRoute::Refused) == (!valid && !ordinary)
    &&& (route == ApprovalBearerRoute::Live) == (valid && now < expiry.unwrap())
    &&& (route == ApprovalBearerRoute::Boundary) == (valid && now == expiry.unwrap())
    &&& (route == ApprovalBearerRoute::Expired) == (valid && expiry.unwrap() < now)
}

pub open spec fn approval_consent_read_rule<T>(independent: Option<Option<T>>, read: bool) -> bool {
    read == independent.is_some()
}

pub open spec fn renewal_token_unavailable_rule(presence: Option<bool>, requires_approval: bool) -> bool {
    requires_approval == (presence == Some(false))
}

pub open spec fn renewal_wake_report_rule<E, T>(outcome: Result<Result<(), E>, T>, log: bool) -> bool {
    match outcome {
        Ok(result) => log == result.is_err(),
        Err(_) => log,
    }
}

pub open spec fn renewal_consent_observation_rule<T>(read: Result<Option<T>, ()>, evidence: Option<T>) -> bool {
    match read {
        Ok(grant) => evidence == grant,
        Err(()) => evidence.is_none(),
    }
}

pub open spec fn renewal_allowed(
    approval: i64,
    present: bool,
    last_disabled: Option<i64>,
    recorded_id: Option<Option<u128>>,
    current_grant: Option<(u128, u64)>,
    allowed: bool,
) -> bool {
    let grant = current_grant.unwrap_or((0u128, 0u64));
    allowed == (present && approval > last_disabled.unwrap_or(0)
        && 0 < approval && current_grant.is_some()
        && (recorded_id == Some(Some(grant.0))
            || (recorded_id.is_none() && grant.1 as int <= approval as int)))
}

pub open spec fn service_is_covered(service: String, grant: Seq<String>) -> bool {
    exists |i: int| 0 <= i < grant.len() && (#[trigger] grant[i])@ == service@
}

pub open spec fn covered_prefix(required: Seq<String>, grant: Seq<String>, len: int) -> bool {
    forall |i: int| 0 <= i < len ==> service_is_covered(#[trigger] required[i], grant)
}

pub open spec fn renewal_scope_coverage(
    all_services: bool,
    required: Seq<String>,
    allowed: Seq<String>,
    covers: bool,
) -> bool {
    covers == (all_services || covered_prefix(required, allowed, required.len() as int))
}

pub open spec fn renewal_scope_match_result(
    held: (i64, i64), current: (i64, i64), matches: bool,
) -> bool {
    matches == (held == current)
}

pub open spec fn renewal_wake_result(claim_revision: i64, owner_revision: i64, current: bool) -> bool {
    current == (claim_revision == owner_revision)
}

pub open spec fn renewal_notice_result(
    approval_required: bool, scope_needs_key: bool, expiry: Option<u64>, now: u64, due: bool,
) -> bool {
    due == (approval_required && (scope_needs_key
        || (expiry.is_some() && expiry.unwrap() as int - now as int <= 604800)))
}

pub open spec fn renewal_hold_result(
    previous: Option<(i64, bool)>, announce: bool, now_ms: i64, hold: RenewalHold,
) -> bool {
    let prior = previous.unwrap_or((0, false));
    let incremented = prior.0 as int + 1;
    let failure = if incremented > i64::MAX { i64::MAX as int } else { incremented };
    &&& hold.failures == failure
    &&& hold.notice == (prior.1 || announce)
    &&& hold.append_notice == (announce && !prior.1)
    &&& (failure <= 1 ==> hold.retry_at_ms as int == renewal_deadline(now_ms, 60000))
    &&& (failure == 2 ==> hold.retry_at_ms as int == renewal_deadline(now_ms, 120000))
    &&& (failure == 3 ==> hold.retry_at_ms as int == renewal_deadline(now_ms, 300000))
    &&& (failure >= 4 ==> hold.retry_at_ms as int == renewal_deadline(now_ms, 900000))
}

pub open spec fn renewal_deadline(now_ms: i64, delay: int) -> int {
    if now_ms as int + delay > i64::MAX { i64::MAX as int } else { now_ms as int + delay }
}

pub open spec fn renewal_notice_visibility(active: bool, matching_hold: Option<bool>, visible: bool) -> bool {
    visible == (active && matching_hold == Some(true))
}

pub open spec fn renewal_approval_candidate(
    terminal: bool, operation_in_flight: bool, authority_id: Option<&[u8]>, eligible: bool,
) -> bool {
    eligible == (terminal && !operation_in_flight && authority_id.is_some()
        && seq![111u8, 119u8, 110u8, 101u8, 114u8, 45u8, 97u8, 112u8, 105u8, 58u8]
            .is_prefix_of(authority_id.unwrap()@))
}

pub open spec fn renewal_agent_eligibility(
    live: bool, stopping: bool, approved: RenewalAgentLineage, observed: RenewalAgentLineage,
    eligible: bool,
) -> bool {
    eligible == (live && !stopping
        && approved.agent@ == observed.agent@
        && approved.sandbox@ == observed.sandbox@
        && approved.owner@ == observed.owner@
        && approved.created_at@ == observed.created_at@
        && approved.conversation.is_some() && observed.conversation.is_some()
        && approved.conversation.unwrap()@ == observed.conversation.unwrap()@)
}

pub open spec fn renewal_evidence_retention(
    id: &str, current: Option<&str>, pending: Seq<String>, keep: bool,
) -> bool {
    keep == ((current.is_some() && current.unwrap()@ == id@)
        || (exists |i: int| 0 <= i < pending.len() && (#[trigger] pending[i])@ == id@))
}

pub open spec fn live_approval_refusal_result(route: ApprovalBearerRoute, defer: bool) -> bool {
    &&& (route == ApprovalBearerRoute::Boundary ==> defer)
    &&& (route == ApprovalBearerRoute::Expired ==> defer)
    &&& (defer ==> route == ApprovalBearerRoute::Boundary || route == ApprovalBearerRoute::Expired)
}

pub open spec fn renewal_parent_write_result(matched: u64, applied: bool) -> bool {
    applied == (matched == 1)
}

pub open spec fn renewal_continuation_result(
    authority: Option<&[u8]>, needs_key: bool, pending_key: bool, revoke_debt: bool,
    maintenance: Option<(bool, bool)>, plan: RenewalContinuation,
) -> bool {
    let api = authority.is_some()
        && seq![111u8, 119u8, 110u8, 101u8, 114u8, 45u8, 97u8, 112u8, 105u8, 58u8]
            .is_prefix_of(authority.unwrap()@);
    let unsettled = api && (needs_key || pending_key || revoke_debt);
    if unsettled || (maintenance.is_some() && (maintenance.unwrap().0 || maintenance.unwrap().1)) {
        plan == RenewalContinuation::Renew
    } else if maintenance.is_none() {
        plan == RenewalContinuation::ReadMaintenance
    } else {
        plan == RenewalContinuation::Ordinary
    }
}

pub open spec fn renewal_revocation_debt_result(
    request: (&str, &str), retained: Seq<(&str, &str)>, found: bool,
) -> bool {
    found == (exists |i: int| 0 <= i < retained.len() && {
        let debt = #[trigger] retained[i];
        debt.0@ == request.0@ && debt.1@ == request.1@
    })
}


pub open spec fn retained_approval_positions_prefix(
    approval_ids: Seq<&str>, current: Option<&str>, pending: Seq<String>,
    end: nat,
) -> Seq<usize>
    recommends end <= approval_ids.len(),
    decreases end,
{
    if end == 0 {
        seq![]
    } else {
        let index = (end - 1) as int;
        let retained = retained_approval_positions_prefix(approval_ids, current, pending, index as nat);
        if renewal_evidence_retention(approval_ids[index], current, pending, true) {
            retained.push(index as usize)
        } else {
            retained
        }
    }
}


pub open spec fn retained_approval_positions_rule(
    approval_ids: Seq<&str>, current: Option<&str>, pending: Seq<String>, positions: Seq<usize>,
) -> bool {
    positions == retained_approval_positions_prefix(approval_ids, current, pending, approval_ids.len())
}

}
