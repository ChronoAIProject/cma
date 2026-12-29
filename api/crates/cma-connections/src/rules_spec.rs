verus! {

pub open spec fn wire(result: (u16, &'static str, &'static str), status: u16, code: &'static str, detail: &'static str) -> bool {
    result.0 == status && result.1@ == code@ && result.2@ == detail@
}

pub open spec fn problem_rule(error: ConnectionError, result: (u16, &'static str, &'static str)) -> bool {
    &&& (error is Forbidden) ==> wire(result, 403, "forbidden", "This account cannot connect services for this operation.")
    &&& (error is NotFound) ==> wire(result, 404, "connection_target_not_found", "The selected sandbox, profile or session is no longer available.")
    &&& (error is Invalid) ==> wire(result, 422, "invalid_connection_request", "This service is not required by the selected sandbox.")
    &&& (error is Unavailable) ==> wire(result, 503, "connection_unavailable", "The connection could not be verified. Please try again.")
    &&& (error is Changed) ==> wire(result, 409, "connection_changed", "This connection attempt has changed. Please reconnect to continue.")
}

pub open spec fn consent_rule(owner_session: bool, catalog: bool, agent: bool, agent_access: bool, result: Consent) -> bool {
    &&& (result is SelectedServices) <==> (owner_session && !catalog)
    &&& (result is SkillCatalog) <==> (owner_session && catalog && agent && agent_access)
}

pub open spec fn service_selection_rule(required: bool, force: bool, subscription: bool, result: bool) -> bool {
    !result <==> (!required || (force && !subscription))
}

pub open spec fn handoff_url_rule(https: bool, has_user: bool, has_password: bool, result: bool) -> bool {
    !result <==> (!https || has_user || has_password)
}

pub open spec fn requirement_path_rule(agent: bool, has_active: bool, result: bool) -> bool {
    !result <==> (!agent || has_active)
}

pub open spec fn active_mask_rule(selected: bool, observed: bool, satisfied: bool, result: bool) -> bool {
    !result <==> (!selected || !observed || satisfied)
}

pub open spec fn intent_rule(bytes: usize, control: bool, result: bool) -> bool {
    !result <==> (bytes == 0 || bytes > 256 || control)
}

pub open spec fn observe_login_rule(pending: bool, expired: bool, stale: bool, result: PendingState) -> bool {
    &&& (result is Expired) <==> (pending && expired)
    &&& (result is Keep) <==> (!pending || (!expired && !stale))
}

pub open spec fn owns_pending_rule(matches_intent: bool, pending: bool, result: bool) -> bool {
    !result <==> (!matches_intent || !pending)
}

pub open spec fn expired_write_rule(expired: bool, writes_expiry: bool, result: bool) -> bool {
    !result <==> (!expired || writes_expiry)
}

pub open spec fn token_expiry_rule(remaining: Option<u128>, result: bool) -> bool {
    result <==> (remaining is Some && remaining->Some_0 > 120 * 1_000_000_000)
}

pub open spec fn reusable_rule(usable: bool, forced: bool, refreshed: bool, result: bool) -> bool {
    !result <==> (!usable || (forced && !refreshed))
}

pub open spec fn refresh_authority_rule(incarnation_matches: bool, holder_matches: bool, result: bool) -> bool {
    !result <==> (!incarnation_matches || !holder_matches)
}

pub open spec fn delivered_generation_rule(
    active: bool, delivered: bool, pending: bool, generation: u64, floor: u64, current: u64, result: bool,
) -> bool {
    !result <==> (!active || !delivered || pending || generation <= floor || generation != current)
}

pub open spec fn applying_binding_rule(revision: u64, scheduled: bool, result: bool) -> bool {
    !result <==> (revision == 0 || !scheduled)
}

pub open spec fn escaped_width_rule(byte: u8, result: usize) -> bool {
    let short_escape = byte == 34 || byte == 92 || 8 <= byte <= 10 || 12 <= byte <= 13;
    &&& (result == 2) <==> short_escape
    &&& (result == 6) <==> (byte < 32 && !short_escape)
    &&& (result == 1) <==> (byte >= 32 && !short_escape)
}

pub open spec fn bytes_sum(parts: Seq<usize>) -> nat
    decreases parts.len(),
{
    if parts.len() == 0 { 0 } else { bytes_sum(parts.drop_last()) + parts.last() as nat }
}

pub open spec fn sum_rule(parts: Seq<usize>, result: Option<usize>) -> bool {
    match result {
        Some(bytes) => bytes as nat == bytes_sum(parts),
        None => bytes_sum(parts) > usize::MAX,
    }
}

proof fn prefix_sum_bound(parts: Seq<usize>, length: int)
    requires 0 <= length <= parts.len(),
    ensures bytes_sum(parts.take(length as int)) <= bytes_sum(parts),
    decreases parts.len(),
{
    if length == parts.len() {
        assert(parts.take(length as int) =~= parts);
    } else {
        assert(parts.take(length as int) =~= parts.drop_last().take(length as int));
        prefix_sum_bound(parts.drop_last(), length);
    }
}

}
