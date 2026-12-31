verus! {

pub open spec fn wire(result: (u16, &'static str, &'static str), status: u16, code: &'static str, detail: &'static str) -> bool {
    result.0 == status && result.1@ == code@ && result.2@ == detail@
}

pub open spec fn problem_rule(error: ConnectionError, result: (u16, &'static str, &'static str)) -> bool {
    &&& (error is Forbidden) ==> wire(result, 403, "forbidden", "This account cannot connect services for this operation.")
    &&& (error is SubscriptionCaller) ==> wire(result, 403, "subscription_sign_in_requires_external_caller", "Use the owner's browser or a personal agent key outside all of this owner's Sandboxes. The owner must confirm sign-in.")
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

pub open spec fn handoff_plan_rule<T>(mode: HandoffMode<T>, service: &str, result: Option<HandoffPlan<T>>) -> bool {
    match mode {
        HandoffMode::Hosted => match result {
            Some(HandoffPlan::Hosted { read_code }) => read_code <==> service@ == "cma:codex-subscription"@,
            _ => false,
        },
        HandoffMode::Manual(Some(url)) => result == Some(HandoffPlan::Manual { url, seconds: 900 }),
        _ => result is None,
    }
}

pub open spec fn handoff_url_rule(https: bool, has_user: bool, has_password: bool, result: bool) -> bool {
    !result <==> (!https || has_user || has_password)
}

pub open spec fn browser_service_rule(service: &str, resolved: Seq<&str>, force: bool, accepted: bool) -> bool {
    accepted <==> (service_selected(service, resolved) && (!force || service@ == "cma:codex-subscription"@))
}

pub open spec fn browser_handoff_url_rule(scheme: &str, username: &str, password: Option<&str>, accepted: bool) -> bool {
    accepted <==> (scheme@ == "https"@ && username@.len() == 0 && password is None)
}

pub open spec fn browser_consent_grant_rule(
    session: Option<&str>, subject: &str, catalog: bool, agent: bool,
    agent_access: bool, grant: Option<ConsentGrant>,
) -> bool {
    let owns_session = session is Some && session->Some_0@ == subject@;
    let selected_scope = owns_session && !catalog;
    let catalog_scope = owns_session && catalog && agent && agent_access;
    &&& (grant is Some) <==> (selected_scope || catalog_scope)
    &&& selected_scope ==> match grant {
        Some(ConsentGrant::ResolvedExcept(excluded)) => excluded@ == "cma:codex-subscription"@,
        _ => false,
    }
    &&& catalog_scope ==> match grant {
        Some(ConsentGrant::Only(service)) => service@ == "ornn-api"@,
        _ => false,
    }
}

pub open spec fn consent_service_prefix<'a>(resolved: Seq<&'a str>, excluded: &str, length: nat) -> Seq<&'a str>
    decreases length
{
    if length == 0 {
        Seq::empty()
    } else {
        let previous = consent_service_prefix(resolved, excluded, (length - 1) as nat);
        let service = resolved[length - 1];
        if service@ == excluded@ { previous } else { previous.push(service) }
    }
}

pub open spec fn browser_consent_services_rule<'a>(grant: ConsentGrant, resolved: Seq<&'a str>, selected: Seq<&'a str>) -> bool {
    match grant {
        ConsentGrant::Only(service) => selected == seq![service],
        ConsentGrant::ResolvedExcept(excluded) => selected == consent_service_prefix(resolved, excluded, resolved.len()),
    }
}

pub open spec fn requirement_path_rule(agent: bool, has_active: bool, result: bool) -> bool {
    !result <==> (!agent || has_active)
}

pub open spec fn active_mask_rule(
    service: &str, active: Option<&str>, satisfied: Option<bool>, result: bool,
) -> bool {
    result <==> (active is Some && active->Some_0@ == service@ && satisfied == Some(false))
}

pub open spec fn active_subscription_intent_rule(
    active: Option<(&str, &str)>, services: Seq<&str>, metadata: Seq<&str>,
    result: Result<Option<&str>, ConnectionError>,
) -> bool {
    let subscription = active is Some && active->Some_0.0@ == "cma:codex-subscription"@;
    let selected = service_selected("cma:codex-subscription", services);
    let valid = provider_metadata_rule(services, metadata, true);
    &&& !valid ==> result == Err(ConnectionError::Unavailable)
    &&& (valid && !subscription) ==> result == Ok(None)
    &&& (valid && subscription && !selected) ==> result == Err(ConnectionError::Invalid)
    &&& (valid && subscription && selected) ==> match result {
        Ok(Some(intent)) => intent@ == active->Some_0.1@,
        _ => false,
    }
}

pub open spec fn cancel_subscription_intent_rule(
    active: Option<(&str, &str)>, services: Seq<&str>, result: Result<Option<&str>, ConnectionError>,
) -> bool {
    let allowed = active is Some && service_selected(active->Some_0.0, services);
    let subscription = active is Some && active->Some_0.0@ == "cma:codex-subscription"@;
    &&& !allowed ==> result == Err(ConnectionError::Invalid)
    &&& (allowed && !subscription) ==> result == Ok(None)
    &&& (allowed && subscription) ==> match result {
        Ok(Some(intent)) => intent@ == active->Some_0.1@,
        _ => false,
    }
}

pub open spec fn authorization_recovery_rule(available: bool, kinds: Seq<&str>, result: Option<bool>) -> bool {
    &&& (result is Some) <==> (available && service_selected("nyxid", kinds))
    &&& (result is Some) ==> result->Some_0
}

pub open spec fn intent_rule(bytes: usize, control: bool, result: bool) -> bool {
    !result <==> (bytes == 0 || bytes > 256 || control)
}

pub open spec fn observe_login_rule(pending: bool, expired: bool, stale: bool, result: PendingState) -> bool {
    &&& (result is Expired) <==> (pending && expired)
    &&& (result is Keep) <==> (!pending || (!expired && !stale))
}

pub open spec fn login_heartbeat_rule(pending: bool, expired: bool, heartbeat_nanos: Option<u128>, result: PendingState) -> bool {
    &&& (result is Expired) <==> (pending && expired)
    &&& (result is Failed) <==> (pending && !expired && heartbeat_nanos is Some && heartbeat_nanos->Some_0 > 60 * 1_000_000_000int)
}

pub open spec fn owns_pending_rule(matches_intent: bool, pending: bool, result: bool) -> bool {
    !result <==> (!matches_intent || !pending)
}

pub open spec fn subscription_revision_rule(revision: u64, result: Option<u64>) -> bool {
    &&& (result is None) <==> revision == u64::MAX
    &&& (result is Some) ==> result->Some_0 as int == revision as int + 1
}

pub open spec fn subscription_record_owner_rule(expected: &str, observed: Option<&str>, result: bool) -> bool {
    result <==> (observed is Some && observed->Some_0@ == expected@)
}

pub open spec fn subscription_record_selection_rule<T, E>(
    observed: Result<Option<T>, E>, owner_matches: bool, result: Result<T, SubscriptionReadRefusal<E>>,
) -> bool {
    let accepted = observed is Ok && observed->Ok_0 is Some && owner_matches;
    &&& accepted ==> result == Ok(observed->Ok_0->Some_0)
    &&& (observed is Ok && !accepted) ==> result == Err(SubscriptionReadRefusal::SignInRequired)
    &&& (observed is Err) ==> result == Err(SubscriptionReadRefusal::Store(observed->Err_0))
}

pub open spec fn subscription_write_rule<E>(observed: Result<bool, E>, result: Result<SubscriptionWrite, E>) -> bool {
    &&& (result == Ok(SubscriptionWrite::Committed)) <==> observed == Ok(true)
    &&& (result == Ok(SubscriptionWrite::Reread)) <==> observed == Ok(false)
    &&& (observed is Err) ==> result == Err(observed->Err_0)
}

pub open spec fn expired_write_rule(expired: bool, writes_expiry: bool, result: bool) -> bool {
    !result <==> (!expired || writes_expiry)
}

pub open spec fn login_update_rule<S, C, L>(
    state: S, cache: Option<C>, lease: Option<L>, new_state: Option<S>, new_cache: Option<C>,
    after_state: S, after_cache: Option<C>, after_lease: Option<L>,
) -> bool {
    &&& (new_state is None ==> after_state == state)
    &&& (new_state is Some ==> after_state == new_state->Some_0)
    &&& (new_cache is None ==> after_cache == cache && after_lease == lease)
    &&& (new_cache is Some ==> after_cache == new_cache && after_lease is None)
}

pub open spec fn token_expiry_rule(remaining: Option<u128>, result: bool) -> bool {
    result <==> (remaining is Some && remaining->Some_0 > 120 * 1_000_000_000)
}

pub open spec fn reusable_rule(usable: bool, forced: bool, refreshed: bool, result: bool) -> bool {
    !result <==> (!usable || (forced && !refreshed))
}

pub open spec fn refresh_authority_rule(
    current_incarnation: &str, claimed_incarnation: &str,
    current_holder: Option<&str>, claimed_holder: Option<&str>, result: bool,
) -> bool {
    result <==> (current_incarnation@ == claimed_incarnation@
        && current_holder is Some && claimed_holder is Some
        && current_holder->Some_0@ == claimed_holder->Some_0@)
}

pub open spec fn refresh_wait_rule(lease: Option<(i128, i128)>, result: bool) -> bool {
    result <==> (lease is Some && lease->Some_0.0 < lease->Some_0.1)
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
    result as int == json_byte_width(byte)
}

pub open spec fn json_byte_width(byte: u8) -> int {
    if byte == 34 || byte == 92 || 8 <= byte <= 10 || 12 <= byte <= 13 {
        2
    } else if byte < 32 {
        6
    } else {
        1
    }
}

pub open spec fn json_escaped_bytes(bytes: Seq<u8>) -> int
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 } else {
        json_escaped_bytes(bytes.drop_last()) + json_byte_width(bytes.last())
    }
}

proof fn json_escape_bound(bytes: Seq<u8>)
    ensures json_escaped_bytes(bytes) <= 6 * bytes.len(),
    decreases bytes.len(),
{
    if bytes.len() > 0 {
        json_escape_bound(bytes.drop_last());
    }
}

pub open spec fn native_escaped_bytes_rule(bytes: Seq<u8>, result: Option<usize>) -> bool {
    &&& (result is Some) <==> json_escaped_bytes(bytes) <= usize::MAX
    &&& (result is Some) ==> result->Some_0 as int == json_escaped_bytes(bytes)
}

pub open spec fn native_request_bytes_rule(request: NativeRefreshRequest, version: Seq<u8>, result: Option<usize>) -> bool {
    // Maximum wire lengths including the final LF and, on requests, up to
    // 20 bytes of unsigned decimal ID. Only the initialize request has a version.
    let maximum = match request {
        NativeRefreshRequest::Initialize { .. } => 167 + json_escaped_bytes(version),
        NativeRefreshRequest::Initialized => 25,
        NativeRefreshRequest::ReadAccount { .. } => 83,
    };
    &&& (result is Some) <==> maximum <= usize::MAX
    &&& (result is Some) ==> result->Some_0 as int == maximum
}

pub open spec fn native_request_write_rule(
    before: Seq<u8>, after: Seq<u8>, start: usize, end: usize, input: Seq<u8>, result: Option<usize>,
) -> bool {
    &&& (result is None) <==> start + input.len() > before.len()
    &&& (result is None) ==> end == start && after == before
    &&& (result is Some) ==> {
        &&& result->Some_0 == input.len()
        &&& end == start + input.len()
        &&& after == before.take(start as int) + input + before.skip(end as int)
    }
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

pub open spec fn allocation_bytes_rule(total: int, result: Option<usize>) -> bool {
    &&& (result is Some) <==> total <= u32::MAX as int
    &&& (result is Some) ==> result->Some_0 as int == total
}

pub open spec fn record_copy_bytes_rule(sizes: &RecordCopySizes, result: Option<usize>) -> bool {
    let record = sizes.shared_owner as int + sizes.owner as int + sizes.incarnation as int;
    let login = sizes.intent as int + sizes.login_id as int + sizes.verification_url as int
        + sizes.user_code as int + sizes.worker as int;
    allocation_bytes_rule(record + login + sizes.cache as int + sizes.holder as int, result)
}

#[verifier::prophetic]
pub open spec fn refresh_replacement_measure_available<'a, T, D, F: FnOnce(&'a T) -> usize>(
    change: &RecordChange<'a, T, D>, measure: F,
) -> bool {
    match change {
        RecordChange::Finish(CacheUpdate::Replace(cache)) => measure.requires((*cache,)),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn refresh_replacement_bytes_rule<'a, T, D, F: FnOnce(&'a T) -> usize>(
    change: &RecordChange<'a, T, D>, measure: F, bytes: usize,
) -> bool {
    match change {
        RecordChange::Claim { holder, .. } => bytes == holder.len(),
        RecordChange::Finish(CacheUpdate::Replace(cache)) => measure.ensures((*cache,), bytes),
        RecordChange::Finish(CacheUpdate::Clear | CacheUpdate::Keep) => bytes == 0,
    }
}

pub open spec fn refresh_candidate_bytes_rule(source_copy: usize, replacement: usize, result: Option<usize>) -> bool {
    allocation_bytes_rule(source_copy as int + replacement as int, result)
}

pub open spec fn retained_read_bytes_rule(limit: usize, owner: usize, result: Option<usize>) -> bool {
    allocation_bytes_rule(limit as int + owner as int + 1, result)
}

pub open spec fn request_output_bytes_rule(capacity: usize, owner: usize, result: Option<usize>) -> bool {
    allocation_bytes_rule(capacity as int + owner as int, result)
}

pub open spec fn request_encoding_bytes_rule(output: usize, word: usize, result: Option<usize>) -> bool {
    allocation_bytes_rule(output as int + 8 * word as int, result)
}

pub open spec fn cache_decode_bytes_rule(bytes: usize, word: usize, owner: usize, result: Result<usize, CacheDecodeSizeError>) -> bool {
    let layout_fits = 30 * bytes as int + 384 <= usize::MAX as int;
    let peak = 40 * bytes as int + 65_971 + 16 * word as int + owner as int;
    &&& (result is Err && result->Err_0 is Layout) <==> !layout_fits
    &&& (result is Ok) <==> (layout_fits && peak <= u32::MAX as int)
    &&& (result is Ok) ==> result->Ok_0 as int == peak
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

pub open spec fn runtime_subscription_rule(
    erasing: bool, owns_credentials: bool, status: &str, bound_runtime: Option<&str>, requested_runtime: &str,
    result: RuntimeSubscriptionAccess,
) -> bool {
    let blocked = status@ == "paused"@ || status@ == "failed"@ || status@ == "retiring"@ || status@ == "retired"@;
    let runtime_matches = bound_runtime is Some && bound_runtime->Some_0@ == requested_runtime@;
    &&& (result is Revoked) <==> erasing
    &&& (result is ReadAgent) <==> (!erasing && owns_credentials && !blocked && runtime_matches)
}

pub open spec fn runtime_agent_rule(
    owner: &str, sandbox_owner: &str, agent_sandbox: &str, sandbox: &str, live: bool, result: bool,
) -> bool {
    !result <==> (!live || owner@ != sandbox_owner@ || agent_sandbox@ != sandbox@)
}

pub open spec fn account_match_rule(observed: &str, expected: &str, result: bool) -> bool {
    !result <==> observed@ != expected@
}

pub open spec fn renewed_cache_rule(previous: &str, renewed: &str, usable: bool, result: bool) -> bool {
    !result <==> (previous@ != renewed@ || !usable)
}

pub open spec fn grant_rule(consent: Consent, result: Option<ConsentGrant>) -> bool {
    match result {
        None => consent is Forbidden,
        Some(ConsentGrant::Only(service)) => consent is SkillCatalog && service@ == "ornn-api"@,
        Some(ConsentGrant::ResolvedExcept(service)) =>
            consent is SelectedServices && service@ == "cma:codex-subscription"@,
    }
}

pub open spec fn repository_observation_rule(approval: bool, access_target: bool, result: bool) -> bool {
    !result <==> (!approval || !access_target)
}

pub open spec fn repository_scope_rule<T>(
    operation: Option<T>, id: Option<&str>, result: Result<Option<RepositoryScope<'_, T>>, ConnectionError>,
) -> bool {
    &&& (operation is None && id is None) ==> result == Ok(None)
    &&& (operation is None && id is Some) ==> result == Err(ConnectionError::Invalid)
    &&& (operation is Some && id is None) ==> result == Ok(Some(RepositoryScope::Inventory(operation->Some_0)))
    &&& (operation is Some && id is Some) ==> match result {
        Ok(Some(RepositoryScope::Exact { id: selected, operation: requested })) =>
            selected@ == id->Some_0@ && requested == operation->Some_0,
        _ => false,
    }
}

pub open spec fn repository_actions_rule(inventory: bool, scope_enabled: bool, observe_accounts: bool, result: (bool, bool)) -> bool {
    &&& result.0 <==> (scope_enabled && inventory)
    &&& result.1 <==> (observe_accounts && inventory)
}

pub open spec fn repository_port_rule<T>(
    port: Option<&T>, scope_enabled: bool, requested_scope: bool, result: Result<&T, ConnectionError>,
) -> bool {
    let available = port is Some && (!requested_scope || scope_enabled);
    &&& (result is Ok) <==> available
    &&& (result is Ok) ==> *result->Ok_0 == *port->Some_0
    &&& !available ==> result == Err(ConnectionError::NotFound)
}

pub open spec fn native_completion_rule(observed: &str, expected: &str, success: bool, result: NativeLoginCompletion) -> bool {
    &&& (result is InvalidAccount) <==> observed@ != expected@
    &&& (result is ReadCache) <==> (observed@ == expected@ && success)
}

pub open spec fn device_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45
}

pub open spec fn device_code_rule(code: Seq<u8>, result: bool) -> bool {
    result <==> (1 <= code.len() <= 64
        && forall |index: int| 0 <= index < code.len() ==> device_byte(#[trigger] code[index]))
}

pub open spec fn terminate_frame_rule(before: Seq<u8>, after: Seq<u8>) -> bool {
    after =~= before.push(10)
}

pub open spec fn native_frame_rule(size: u64, limit: u64, tail: Option<u8>, result: bool) -> bool {
    !result <==> (size == 0 || size > limit || tail != Some(10))
}

pub open spec fn creation_owner_rule(person: Option<&str>, requester: &str, result: bool) -> bool {
    result <==> (person is Some && person->Some_0@ == requester@)
}

pub open spec fn prerequisite_rows_rule(expected: Seq<&str>, rows: Seq<&str>, accepted: bool) -> bool {
    accepted <==> (valid_metadata_prefix(expected, rows, rows.len() as int) && baseline_rule(expected, rows, true))
}

pub open spec fn login_match_rule(stored: &str, requested: &str, result: bool) -> bool {
    !result <==> stored@ != requested@
}

pub open spec fn binding_progress_rule(
    scope_matches: bool, selected_id: &str, confirmed: Option<u64>, revision: u64, scheduled: bool, result: BindingProgress<'_>,
) -> bool {
    match result {
        BindingProgress::Applied { connection, revision: observed, generation } =>
            scope_matches && confirmed == Some(generation) && connection@ == selected_id@ && observed == revision,
        BindingProgress::Applying { connection, revision: observed } =>
            scope_matches && confirmed is None && revision > 0 && scheduled && connection@ == selected_id@ && observed == revision,
        BindingProgress::Unknown => !scope_matches || (confirmed is None && (revision == 0 || !scheduled)),
        BindingProgress::Unselected => false,
    }
}

pub open spec fn repository_binding_rule(
    sandbox: BindingSandbox, managed: bool, credential_valid: bool,
    selection: Option<BindingSelection<'_>>, result: BindingProgress<'_>,
) -> bool {
    let eligible = sandbox.runtime_matches && !sandbox.operation_in_flight && sandbox.valid
        && managed && credential_valid;
    &&& (!eligible ==> result is Unknown)
    &&& (result is Unselected) <==> (eligible && selection is None)
    &&& match selection {
        Some(chosen) if eligible => binding_progress_rule(
            chosen.in_scope, chosen.connection, chosen.confirmed_generation,
            chosen.revision, chosen.rotation_scheduled, result,
        ),
        _ => true,
    }
}

pub open spec fn binding_runtime_rule(
    provisioned: Option<u64>, agent: Option<u64>, scope: Option<bool>, result: bool,
) -> bool {
    result <==> (agent is Some && provisioned == Some(agent->Some_0) && scope != Some(false))
}

pub open spec fn refresh_cache_rule<T>(
    outcome: Result<&T, Option<SubscriptionError>>, result: CacheUpdate<'_, T>,
) -> bool {
    let clears = outcome == Err(Some(SubscriptionError::SignInRequired));
    &&& (result is Replace) <==> outcome is Ok
    &&& match result {
        CacheUpdate::Replace(cache) => outcome == Ok(cache),
        _ => true,
    }
    &&& (result is Clear) <==> clears
}

pub open spec fn refresh_publication_rule<T, E>(
    written: Result<bool, E>, outcome: Result<T, E>, result: Result<RefreshPublication<T, E>, E>,
) -> bool {
    match result {
        Ok(RefreshPublication::Committed(carried)) => written == Ok(true) && carried == outcome,
        Ok(RefreshPublication::Retry(carried)) => written == Ok(false) && carried == outcome,
        Err(error) => written == Err(error),
    }
}

pub open spec fn scope_agent_rule(owner: &str, caller: &str, live: bool, stopping: bool, result: bool) -> bool {
    !result <==> (owner@ != caller@ || !live || stopping)
}

pub open spec fn scope_sandbox_rule(
    owner: &str, caller: &str, sandbox: &str, agent_sandbox: &str,
    retired: bool, managed: bool, result: bool,
) -> bool {
    !result <==> (owner@ != caller@ || sandbox@ != agent_sandbox@ || retired || !managed)
}

pub open spec fn service_selected(service: &str, selected: Seq<&str>) -> bool {
    exists |i: int| 0 <= i < selected.len() && (#[trigger] selected[i])@ == service@
}

pub open spec fn first_service_index_rule(service: &str, services: Seq<&str>, result: Option<usize>) -> bool {
    match result {
        None => !service_selected(service, services),
        Some(index) => {
            &&& index < services.len()
            &&& services[index as int]@ == service@
            &&& forall |i: int| 0 <= i < index ==> (#[trigger] services[i])@ != service@
        }
    }
}

pub open spec fn valid_metadata_prefix(expected: Seq<&str>, metadata: Seq<&str>, length: int) -> bool {
    &&& forall |i: int| 0 <= i < length ==> service_selected(#[trigger] metadata[i], expected)
    &&& forall |i: int, j: int| 0 <= i < j < length ==> (#[trigger] metadata[i])@ != (#[trigger] metadata[j])@
}

pub open spec fn provider_metadata_rule(expected: Seq<&str>, metadata: Seq<&str>, result: bool) -> bool {
    result <==> valid_metadata_prefix(expected, metadata, metadata.len() as int)
}

pub open spec fn all_services_ready_rule(states: Seq<bool>, result: bool) -> bool {
    result <==> (forall |i: int| 0 <= i < states.len() ==> states[i])
}

pub open spec fn service_membership_rule(service: &str, selected: Seq<&str>, result: bool) -> bool {
    result <==> service_selected(service, selected)
}

pub open spec fn baseline_rule(baseline: Seq<&str>, selected: Seq<&str>, result: bool) -> bool {
    result <==> (forall |i: int| 0 <= i < baseline.len() ==> service_selected(#[trigger] baseline[i], selected))
}

pub open spec fn scoped_consent_rule(service: &str, excluded: &str, result: bool) -> bool {
    !result <==> service@ == excluded@
}

pub open spec fn cache_file_rule(regular: bool, length: u64, links: u64, mode: u32, result: bool) -> bool {
    !result <==> (!regular || length > 131_072 || links != 1 || mode % 64 != 0)
}

pub open spec fn admitted_claim_rule(record_local: bool, holder_local: bool, result: bool) -> bool {
    !result <==> (!record_local || !holder_local)
}

pub open spec fn owned_payload_rule<T>(local: bool, payload: T, result: Option<T>) -> bool {
    &&& (result is Some) <==> local
    &&& (result is Some) ==> result->Some_0 == payload
}

pub open spec fn admitted_error_rule<T>(adapter_local: Option<bool>, error: T, result: Option<T>) -> bool {
    &&& (result is None) <==> adapter_local == Some(false)
    &&& (result is Some) ==> result->Some_0 == error
}

pub open spec fn native_home_rule(
    same_owner: bool, generation: u128, expected: u128, retained_local: bool, requested_local: bool, result: bool,
) -> bool {
    !result <==> (!same_owner || generation != expected || !retained_local || !requested_local)
}

pub open spec fn native_directory_rule(
    directory: bool, observed: (u64, u64), expected: (u64, u64), result: bool,
) -> bool {
    result <==> (directory && observed == expected)
}

pub open spec fn native_cache_custody_rule(home_local: bool, attachment_local: bool, result: bool) -> bool {
    !result <==> (!home_local || !attachment_local)
}

pub open spec fn regular_single_link_rule(regular: bool, links: u64, result: bool) -> bool {
    !result <==> (!regular || links != 1)
}

pub open spec fn consume_owned_read_rule<T>(before: Option<T>, after: Option<T>, result: Option<T>) -> bool {
    result == before && after is None
}

pub open spec fn native_cache_open_error_rule(raw: Option<i32>, invalid: [i32; 3], result: bool) -> bool {
    result <==> (raw is Some && invalid@.contains(raw->Some_0))
}

pub open spec fn device_url_rule(
    scheme: &str, host: Option<&str>, path: &str, username: &str, password: Option<&str>,
    query: Option<&str>, fragment: Option<&str>, result: bool,
) -> bool {
    let origin = scheme@ == "https"@ && host is Some && host->Some_0@ == "auth.openai.com"@;
    let plain = username@.len() == 0 && password is None && query is None && fragment is None;
    result <==> (origin && plain && path@ == "/codex/device"@)
}

pub open spec fn native_account_type_rule(account: Option<&str>, result: bool) -> bool {
    result <==> (account is Some && account->Some_0@ == "chatgpt"@)
}

pub open spec fn native_cache_length_rule(length: usize, result: bool) -> bool {
    result <==> length <= 131_072
}

pub open spec fn native_cache_identity_rule(
    refresh_nonblank: bool, id_nonblank: bool, account_size: usize, account_control: bool, result: bool,
) -> bool {
    !result <==> (!refresh_nonblank || !id_nonblank || account_size == 0 || account_size > 256 || account_control)
}

pub open spec fn native_cache_payload_rule(parts: [Option<&str>; 4], result: Option<&str>) -> bool {
    &&& (result is Some) <==> (parts@[0] is Some && parts@[1] is Some && parts@[2] is Some && parts@[3] is None)
    &&& (result is Some) ==> result->Some_0@ == parts@[1]->Some_0@
}

pub open spec fn runtime_token_owner_rule(
    agent_owner: &str, sandbox_owner: &str, agent_sandbox: &str, sandbox: &str,
    live: bool, result: Option<&str>,
) -> bool {
    if runtime_agent_rule(agent_owner, sandbox_owner, agent_sandbox, sandbox, live, true) {
        result is Some && result->Some_0@ == sandbox_owner@
    } else {
        result is None
    }
}

#[verifier::prophetic]
pub open spec fn cache_copy_available<'a, T, F: FnOnce(&'a T) -> T>(change: CacheUpdate<'a, T>, copy: F) -> bool {
    match change {
        CacheUpdate::Replace(value) => copy.requires((value,)),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn applied_cache_rule<'a, T, F: FnOnce(&'a T) -> T>(
    before: Option<T>, change: CacheUpdate<'a, T>, copy: F, result: Option<T>,
) -> bool {
    match change {
        CacheUpdate::Keep => result == before,
        CacheUpdate::Clear => result is None,
        CacheUpdate::Replace(value) => result is Some && copy.ensures((value,), result->Some_0),
    }
}

pub open spec fn native_reply_rule<T>(
    response_id: Option<u64>, request_id: u64, response: Option<T>, result: NativeReply<T>,
) -> bool {
    &&& (result is InspectNotification) <==> response_id != Some(request_id)
    &&& (result is MissingResult) <==> (response_id == Some(request_id) && response is None)
    &&& match result {
        NativeReply::ReturnResult(value) => response == Some(value),
        _ => true,
    }
}

pub open spec fn native_frame_consumption_rule(
    before: bool, count: usize, after: bool, result: usize,
) -> bool {
    result == count && (after <==> (before && count == 0))
}

pub open spec fn native_frame_finish_rule<T, E>(
    outcome: Result<T, E>, usable: bool, result: Result<T, E>,
) -> bool {
    result == outcome && (usable <==> outcome is Ok)
}

pub open spec fn subscription_cas_budget_rule(result: u8) -> bool {
    result == 16
}

pub open spec fn take_subscription_attempt_rule(before: u8, after: u8, granted: bool) -> bool {
    &&& granted <==> before > 0
    &&& after as int + (if granted { 1int } else { 0int }) == before as int
}

#[verifier::prophetic]
pub open spec fn candidate_revision_rule<F: FnOnce(u64) -> u64>(
    before: u64, overflow: F, result: u64,
) -> bool {
    &&& before < u64::MAX ==> result as int == before as int + 1
    &&& before == u64::MAX ==> overflow.ensures((before,), result)
}

#[verifier::prophetic]
pub open spec fn refresh_record_rule<
    'a, O, I, C, P, L, D, Overflow: FnOnce(u64) -> u64,
    MakeLease: FnOnce(&'a str, D) -> L, CopyCache: FnOnce(&'a C) -> C,
>(
    source: SubscriptionRecord<O, I, C, P, L>, change: RecordChange<'a, C, D>,
    overflow: Overflow, new_lease: MakeLease, copy: CopyCache,
    result: SubscriptionRecord<O, I, C, P, L>,
) -> bool {
    &&& result.owner == source.owner
    &&& result.incarnation == source.incarnation
    &&& result.pending == source.pending
    &&& candidate_revision_rule(source.revision, overflow, result.revision)
    &&& refresh_record_fields_rule(source.cache, change, new_lease, copy, result.cache, result.refresh_lease)
}

#[verifier::prophetic]
pub open spec fn enrollment_record_rule<O, I, C, P, L, F: FnOnce(u64) -> u64>(
    source: SubscriptionRecord<O, I, C, P, L>, pending: P, overflow: F,
    result: SubscriptionRecord<O, I, C, P, L>,
) -> bool {
    &&& result.owner == source.owner
    &&& result.incarnation == source.incarnation
    &&& result.cache == source.cache
    &&& result.refresh_lease == source.refresh_lease
    &&& result.pending == Some(pending)
    &&& candidate_revision_rule(source.revision, overflow, result.revision)
}

pub open spec fn launch_grant_source_rule<S, T, R>(
    sandbox: Option<S>, trigger: T, revision: R, result: LaunchGrantSource<S, T, R>,
) -> bool {
    &&& (result is Sandbox) <==> (sandbox is Some)
    &&& match result {
        LaunchGrantSource::Sandbox(id) => sandbox == Some(id),
        LaunchGrantSource::Profile { trigger: selected, revision: digest } =>
            selected == trigger && digest == revision,
    }
}

pub open spec fn connection_metadata_rule<T>(
    ordered: bool, ordinary_agent: bool, satisfied: bool, observed: Option<T>,
    result: Result<ConnectionMetadata<T>, ConnectionError>,
) -> bool {
    let skip = ordinary_agent && satisfied;
    &&& (result is Err) <==> !ordered
    &&& result is Err ==> result == Err(ConnectionError::Unavailable)
    &&& (result is Ok && result->Ok_0 is Skip) <==> (ordered && skip)
    &&& (result is Ok && result->Ok_0 is Read) <==> (ordered && !skip && observed is None)
    &&& match result {
        Ok(ConnectionMetadata::Use(metadata)) => observed == Some(metadata),
        _ => true,
    }
}

pub open spec fn scope_service_retention_rule(
    services: Seq<&str>, excluded: &str, flags: Seq<bool>,
) -> bool {
    &&& flags.len() == services.len()
    &&& forall |i: int| 0 <= i < services.len() ==> (#[trigger] flags[i]) == (services[i]@ != excluded@)
}

#[verifier::prophetic]
pub open spec fn login_record_update_rule<O, I, C, A, D, T, W, S, L, F: FnOnce(u64) -> u64>(
    source: LoginRecord<O, I, C, A, D, T, W, S, L>,
    observed_at: T, state: Option<S>, cache: Option<C>, overflow: F,
    result: LoginUpdate<O, I, C, A, D, T, W, S, L>,
) -> bool {
    &&& (result is Some) <==> (source.pending is Some)
    &&& match result {
        Some(updated) => {
            let old_login = source.pending->Some_0;
            let login = updated.pending->Some_0;
            &&& updated.owner == source.owner && updated.incarnation == source.incarnation
            &&& updated.pending is Some
            &&& login.intent == old_login.intent && login.device == old_login.device
                && login.expires_at == old_login.expires_at && login.worker == old_login.worker
            &&& login.heartbeat_at == observed_at
            &&& login_update_rule(
                old_login.state, source.cache, source.refresh_lease, state, cache,
                login.state, updated.cache, updated.refresh_lease,
            )
            &&& candidate_revision_rule(source.revision, overflow, updated.revision)
        },
        None => true,
    }
}

pub open spec fn native_login_notification_rule(
    method: Option<&str>, login_id: Option<&str>, success: Option<bool>, result: Option<(&str, bool)>,
) -> bool {
    &&& (result is Some) <==> (method is Some && method->Some_0@ == "account/login/completed"@
        && login_id is Some && success is Some)
    &&& (result is Some) ==> (result->Some_0.0@ == login_id->Some_0@
        && result->Some_0.1 == success->Some_0)
}

pub open spec fn ordered_services_rule(expected: Seq<&str>, reported: Seq<&str>, result: bool) -> bool {
    result <==> (expected.len() == reported.len()
        && forall |i: int| 0 <= i < expected.len() ==> (#[trigger] expected[i])@ == (#[trigger] reported[i])@)
}

pub open spec fn login_replay_rule<T>(
    pending: Option<(&str, &T)>, requested: &str, result: Option<&T>,
) -> bool {
    &&& (result is Some) <==> (pending is Some && pending->Some_0.0@ == requested@)
    &&& (result is Some) ==> result->Some_0 == pending->Some_0.1
}

pub open spec fn login_start_cas_rule<E>(
    written: Result<bool, E>, result: Result<LoginStartCas, E>,
) -> bool {
    &&& (result is Err) <==> (written is Err)
    &&& (result is Err) ==> result->Err_0 == written->Err_0
    &&& (result is Ok && result->Ok_0 is StartWorker) <==> (written is Ok && written->Ok_0)
}

#[verifier::prophetic]
pub open spec fn refresh_candidate_available<'a, C, L, D, MakeLease: FnOnce(&'a str, D) -> L, CopyCache: FnOnce(&'a C) -> C>(
    change: RecordChange<'a, C, D>, new_lease: MakeLease, copy: CopyCache,
) -> bool {
    match change {
        RecordChange::Claim { holder, lease_lifetime } => new_lease.requires((holder, lease_lifetime)),
        RecordChange::Finish(update) => cache_copy_available(update, copy),
    }
}

#[verifier::prophetic]
pub open spec fn refresh_record_fields_rule<'a, C, L, D, MakeLease: FnOnce(&'a str, D) -> L, CopyCache: FnOnce(&'a C) -> C>(
    before: Option<C>, change: RecordChange<'a, C, D>, new_lease: MakeLease, copy: CopyCache,
    cache: Option<C>, lease: Option<L>,
) -> bool {
    match change {
        RecordChange::Claim { holder, lease_lifetime } =>
            cache == before && lease is Some && new_lease.ensures((holder, lease_lifetime), lease->Some_0),
        RecordChange::Finish(update) =>
            lease is None && applied_cache_rule(before, update, copy, cache),
    }
}

pub open spec fn target_capability_rule(
    required: TargetCapability, create: bool, use_own: bool, launch: bool, result: Result<(), ConnectionError>,
) -> bool {
    &&& (result is Ok) <==> (
        (create && !(required is UseOwnSandboxes))
        || (use_own && !(required is CreateSandbox))
        || (launch && required is AnyConnection)
    )
    &&& (result is Err) ==> result->Err_0 == ConnectionError::Forbidden
}

pub open spec fn visible_target_rule(
    owner: &str, caller: &str, active: bool, public: bool, result: bool,
) -> bool {
    result <==> (active && !(!public && owner@ != caller@))
}

pub open spec fn unmanaged_prerequisite_rule(valid: bool, present: bool, result: bool) -> bool {
    !result <==> (!valid || !present)
}

pub open spec fn missing_services<T>(rows: Seq<(&T, bool)>, prefix: nat) -> Seq<&T>
    decreases prefix,
{
    if prefix == 0 {
        Seq::empty()
    } else {
        let last = rows[prefix - 1];
        let earlier = missing_services(rows, (prefix - 1) as nat);
        if last.1 { earlier.push(last.0) } else { earlier }
    }
}

pub open spec fn missing_prerequisite_rule<T>(rows: Seq<(&T, bool)>, result: Seq<&T>) -> bool {
    result == missing_services(rows, rows.len())
}

pub open spec fn native_frame_chunk_limit(available: Seq<u8>, remaining: usize) -> int {
    if available.len() <= remaining { available.len() as int } else { remaining as int }
}

pub open spec fn native_frame_chunk_rule(
    available: Seq<u8>, remaining: usize, result: (usize, bool),
) -> bool {
    let (consumed, newline) = result;
    let limit = native_frame_chunk_limit(available, remaining);
    &&& consumed as int <= limit
    &&& newline ==> (consumed > 0 && available[consumed as int - 1] == 10u8)
    &&& !newline ==> consumed as int == limit
    &&& forall |i: int| 0 <= i < consumed as int - (if newline { 1int } else { 0int }) ==> available[i] != 10u8
}

pub open spec fn native_frame_start_rule<T>(usable: bool, admitted: T, result: Option<T>) -> bool {
    &&& (result is Some) <==> usable
    &&& result is Some ==> result == Some(admitted)
}

pub open spec fn native_frame_remaining_rule(buffer: Seq<u8>, used: usize, result: Option<usize>) -> bool {
    &&& (result is Some) <==> (used < buffer.len())
    &&& result is Some ==> result->Some_0 as int == buffer.len() - used as int
}

pub open spec fn native_frame_append_rule(
    before: Seq<u8>, after: Seq<u8>, prior: usize, used: usize, available: Seq<u8>,
    result: NativeFrameAdvance,
) -> bool {
    let (copied, stopped) = match result {
        NativeFrameAdvance::End => (0usize, false),
        NativeFrameAdvance::Consume { count, after } => (count, after is Complete),
    };
    &&& (result is Consume) <==> (copied > 0)
    &&& used as int == prior as int + copied as int
    &&& used <= before.len()
    &&& copied <= available.len()
    &&& native_frame_chunk_rule(available, (before.len() - prior) as usize, (copied, stopped))
    &&& after == before.take(prior as int) + available.take(copied as int) + before.skip(used as int)
}

pub open spec fn written_frame_rule(buffer: Seq<u8>, used: usize, limit: usize, accepted: bool) -> bool {
    accepted <==> (0 < used <= buffer.len() && used <= limit && buffer[used as int - 1] == 10u8)
}

pub open spec fn pending_login_tag_rule(state: u8, pending: bool) -> bool {
    pending <==> (state == 0)
}

pub open spec fn login_clock_nanos_rule(before_epoch: bool, seconds: u64, nanos: u32, at: i128) -> bool {
    let magnitude = seconds as int * 1_000_000_000 + nanos as int;
    at as int == (if before_epoch { -magnitude } else { magnitude })
}

pub open spec fn timed_login_rule(
    state: u8, now: i128, deadline: i128, heartbeat_nanos: Option<u128>, result: PendingState,
) -> bool {
    login_heartbeat_rule(state == 0, deadline <= now, heartbeat_nanos, result)
}

pub open spec fn native_device_login_rule<T, E>(
    url: NativeDeviceEndpoint, code: Seq<u8>, parsed_id: Result<T, E>, accepted: bool,
) -> bool {
    accepted <==> (
        parsed_id is Ok && device_code_rule(code, true)
        && device_url_rule(url.scheme, url.host, url.path, url.username, url.password, url.query, url.fragment, true)
    )
}

pub open spec fn subscription_result_bytes_rule(
    shared_owner: usize, access_token: usize, account_capacity: usize, plan_capacity: Option<usize>,
    result: Option<usize>,
) -> bool {
    let inline = shared_owner as int + access_token as int;
    let owned_strings = account_capacity as int + (if plan_capacity is Some { plan_capacity->Some_0 as int } else { 0int });
    allocation_bytes_rule(inline + owned_strings, result)
}

pub open spec fn projected_requirement_state_rule<T>(
    reported: T, missing: T, service: &str, active: Option<&str>, satisfied: Option<bool>, result: T,
) -> bool {
    let mask = active is Some && active->Some_0@ == service@ && satisfied == Some(false);
    &&& mask ==> result == missing
    &&& !mask ==> result == reported
}

pub open spec fn unique_selection_rule(services: Seq<&str>, result: bool) -> bool {
    result <==> (forall |i: int, j: int| 0 <= i < j < services.len()
        ==> (#[trigger] services[i])@ != (#[trigger] services[j])@)
}

pub open spec fn completed_login_rule<T>(
    observed: Result<(T, bool), LoginFailure>, result: Result<T, LoginFailure>,
) -> bool {
    &&& (result is Ok) <==> (observed is Ok && observed->Ok_0.1)
    &&& (result is Ok) ==> result->Ok_0 == observed->Ok_0.0
    &&& (observed is Err) ==> result == Err(observed->Err_0)
    &&& (observed is Ok && !observed->Ok_0.1) ==> result == Err(LoginFailure::Failed)
}

pub open spec fn repository_prerequisite_rule<T>(
    status: RepositoryScopeStatus, service: T, result: Result<(), RepositoryScopeRefusal<T>>,
) -> bool {
    &&& (result is Ok) <==> (status is Satisfied)
    &&& (status is NeedsConnection) ==> match result {
        Err(RepositoryScopeRefusal::NeedsConnection(required)) => required == service,
        _ => false,
    }
    &&& (status is Unavailable) ==> (result is Err && result->Err_0 is Unavailable)
}

pub open spec fn row_labels_rule(
    service: &str, provider_name: Option<&str>, model: bool, mode: RowMode, result: RowLabels<'_>,
) -> bool {
    let subscription = service@ == "cma:codex-subscription"@;
    let public_model = service@ == "chrono-llm-public"@;
    &&& subscription ==> result.display_name@ == "My Codex subscription"@
    &&& public_model ==> result.display_name@ == "Chrono LLM (public)"@
    &&& (!subscription && !public_model && provider_name is Some)
        ==> result.display_name@ == provider_name->Some_0@
    &&& (!subscription && !public_model && provider_name is None)
        ==> result.display_name@ == "Required NyxID service"@
    &&& model ==> result.kind@ == "codex"@
    &&& !model ==> result.kind@ == "nyxid"@
    &&& (mode is Hosted) ==> result.connection_mode@ == "hosted"@
    &&& (mode is Manual) ==> result.connection_mode@ == "manual"@
    &&& (mode is Unknown) ==> result.connection_mode@ == "unknown"@
}

pub open spec fn wrapped_subscription_revision_rule(revision: u64, result: u64) -> bool {
    result as int == (revision as int + 1) % 18446744073709551616int
}

pub open spec fn refresh_cached_value_rule<T, E>(
    cached: Option<T>, absent: E, result: Result<T, E>,
) -> bool {
    &&& (cached is Some) ==> result == Ok(cached->Some_0)
    &&& (cached is None) ==> result == Err(absent)
}

pub open spec fn subscription_intent_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    32 <= code && (code < 127 || 160 <= code)
}

pub open spec fn subscription_intent_rule(intent: Seq<char>, result: bool) -> bool {
    result == (
        1 <= vstd::utf8::encode_utf8(intent).len() <= 256
        && forall |i: int| 0 <= i < intent.len() ==> subscription_intent_scalar(#[trigger] intent[i])
    )
}

pub open spec fn subscription_intent_prefix(intent: Seq<char>, rest: Seq<char>) -> bool {
    let read = intent.len() - rest.len();
    &&& 0 <= read <= intent.len()
    &&& rest =~= intent.skip(read)
    &&& forall |i: int| 0 <= i < read ==> subscription_intent_scalar(#[trigger] intent[i])
}

pub open spec fn login_write_expired_rule(now: i128, deadline: i128, state: Option<u8>, result: bool) -> bool {
    result == (deadline <= now && state != Some(EXPIRED_LOGIN_TAG))
}

pub open spec fn subscription_cache_changed_rule(
    original: Option<&str>, current: &str, result: bool,
) -> bool {
    result == (original is Some && original->Some_0@ != current@)
}


pub open spec fn subscription_cache_copy_rule(owner: usize, bytes: usize, result: Option<usize>) -> bool {
    allocation_bytes_rule(owner as int + bytes as int, result)
}

#[verifier::prophetic]
pub open spec fn cache_projection_available<'a, T, U: 'a, E, F: FnOnce(&'a T) -> Result<&'a U, E>>(
    change: CacheUpdate<'a, T>, project: F,
) -> bool {
    match change {
        CacheUpdate::Replace(cache) => project.requires((cache,)),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn cache_projection_rule<'a, T, U: 'a, E, F: FnOnce(&'a T) -> Result<&'a U, E>>(
    change: CacheUpdate<'a, T>, project: F, result: Result<CacheUpdate<'a, U>, E>,
) -> bool {
    &&& (change is Clear) ==> (result is Ok && result->Ok_0 is Clear)
    &&& (change is Keep) ==> (result is Ok && result->Ok_0 is Keep)
    &&& match (change, result) {
        (CacheUpdate::Replace(cache), Ok(CacheUpdate::Replace(payload))) =>
            project.ensures((cache,), Ok(payload)),
        (CacheUpdate::Replace(cache), Err(error)) => project.ensures((cache,), Err(error)),
        (CacheUpdate::Replace(_), _) => false,
        _ => true,
    }
}

pub open spec fn preserve_refresh_result_rule<T, D, S>(
    observed: Option<Result<T, RefreshSourceFailure<D, S>>>, result: AdmittedRefreshOutcome<T, D, S>,
) -> bool {
    &&& (result is TimedOut) <==> (observed is None)
    &&& (observed is Some && observed->Some_0 is Ok)
        ==> result == AdmittedRefreshOutcome::Tokens(observed->Some_0->Ok_0)
    &&& match observed {
        Some(Err(RefreshSourceFailure::Domain(error))) => result == AdmittedRefreshOutcome::Domain(error),
        Some(Err(RefreshSourceFailure::Source(error))) => result == AdmittedRefreshOutcome::Source(error),
        _ => true,
    }
}


pub open spec fn browser_owner_page_rule<C, A, Q, E>(
    enabled: bool, caller: Result<C, A>, query: Result<Q, E>, result: BrowserOwnerPage<C, Q, E>,
) -> bool {
    &&& !enabled ==> result is Disabled
    &&& (enabled && caller is Err) ==> result is SignIn
    &&& (enabled && caller is Ok && query is Err) ==> result == BrowserOwnerPage::Invalid(query->Err_0)
    &&& (enabled && caller is Ok && query is Ok)
        ==> result == (BrowserOwnerPage::Review { caller: caller->Ok_0, query: query->Ok_0 })
}

pub open spec fn retained_consent_owner_rule<T>(
    authorization_header: bool, retained: bool, session_owner: Option<&str>, subject: &str,
    use_sandboxes: bool, credential: Option<&T>, result: Option<&T>,
) -> bool {
    &&& (result is Some) <==> (!authorization_header && retained && use_sandboxes
        && session_owner is Some && session_owner->Some_0@ == subject@ && credential is Some)
    &&& (result is Some) ==> result == credential
}


pub open spec fn connection_target_capability_rule(target: ConnectionTargetKind, result: TargetCapability) -> bool {
    &&& (result is CreateSandbox) <==> target is Profile
    &&& (result is UseOwnSandboxes) <==> (target is AccessRequest || target is AgentServiceAccess)
}

pub open spec fn connection_target_record_rule(
    record: ConnectionTargetRecord, owner: &str, subject: &str, result: bool,
) -> bool {
    let same = owner@ == subject@;
    result == match record {
        ConnectionTargetRecord::Sandbox(status) => same && status != RETIRED_SANDBOX_TARGET_TAG,
        ConnectionTargetRecord::Workspace { removed } => same && !removed,
        ConnectionTargetRecord::Agent(status) => same && status != DELETED_AGENT_TARGET_TAG,
        ConnectionTargetRecord::Profile { retired, visibility } =>
            (same || visibility == PUBLIC_PROFILE_TARGET_TAG) && !retired,
    }
}

pub open spec fn connection_policy_read_rule<T, E>(read: Result<T, E>, result: Option<T>) -> bool {
    &&& (result is Some) <==> read is Ok
    &&& (result is Some) ==> result->Some_0 == read->Ok_0
}


pub open spec fn repository_target_route_rule<T>(scope: Option<T>, result: RepositoryTargetRoute<T>) -> bool {
    &&& (scope is Some) ==> result == RepositoryTargetRoute::ResolveScope(scope->Some_0)
    &&& (scope is None) ==> result is ResolveServices
}

pub open spec fn connection_managed_credential_rule(source: ConnectionCredentialKind, result: bool) -> bool {
    result <==> (source is Managed || source is ManagedConnection)
}

pub open spec fn connection_sandbox_scope_rule(
    owner: &str, subject: &str, sandbox: &str, parent: &str, status: u8, source: ConnectionCredentialKind,
    result: bool,
) -> bool {
    result <==> (owner@ == subject@ && sandbox@ == parent@ && status != RETIRED_SANDBOX_TARGET_TAG
        && (source is Managed || source is ManagedConnection))
}

pub open spec fn initial_repository_selection_rule<T>(
    initial: (&str, &str, &T), selected: Option<(&str, &str)>, result: Option<&T>,
) -> bool {
    &&& (result is Some) <==> (selected is Some && selected->Some_0.0@ == initial.0@
        && selected->Some_0.1@ == initial.1@)
    &&& (result is Some) ==> result == Some(initial.2)
}


pub open spec fn github_binding_selection_rule<T>(valid: bool, selected: Option<(&str, &T)>, result: Option<&T>) -> bool {
    &&& (result is Some) <==> (valid && selected is Some && selected->Some_0.0@ == "api-github"@)
    &&& (result is Some) ==> result == Some(selected->Some_0.1)
}

pub open spec fn subscription_sign_in_required_rule(error: SubscriptionError, result: bool) -> bool {
    !result <==> error != SubscriptionError::SignInRequired
}

pub open spec fn subscription_refresh_timeout_rule<T>(
    observed: Option<Result<T, SubscriptionError>>,
    result: Result<T, SubscriptionError>,
) -> bool {
    &&& (observed is None) ==> result == Err(SubscriptionError::Unavailable)
    &&& (observed is Some) ==> result == observed->Some_0
}

pub open spec fn previous_subscription_account_rule(expected: Option<&str>, observed: &str, result: bool) -> bool {
    !result <==> (expected is Some && expected->Some_0@ != observed@)
}

pub open spec fn refresh_domain_error_rule<D, S>(
    observed: &RefreshSourceFailure<D, S>, result: Option<&D>,
) -> bool {
    &&& (result is Some) <==> observed is Domain
    &&& match observed {
        RefreshSourceFailure::Domain(error) => result == Some(error),
        RefreshSourceFailure::Source(_) => true,
    }
}

pub open spec fn native_home_plan_rule<T>(cache: Option<T>, result: NativeHomePlan<T>) -> bool {
    &&& result.directory_mode == 0o700
    &&& (result.seed is Some) <==> cache is Some
    &&& (result.seed is Some) ==> result.seed->Some_0 == (cache->Some_0, 0o600u32)
}

pub open spec fn native_spawn_result_rule<C, E>(observed: Result<C, E>, result: NativeSpawn<C, E>) -> bool {
    &&& result.child == observed
    &&& result.remove_home <==> observed is Err
}

pub open spec fn native_cleanup_rule<R, E, H>(runtime: Result<R, E>, home: Option<H>, result: Option<(R, Option<H>)>) -> bool {
    &&& (result is Some) <==> runtime is Ok
    &&& (result is Some) ==> result->Some_0 == (runtime->Ok_0, home)
}

pub open spec fn native_login_failure_rule(error: SubscriptionError, result: LoginFailure) -> bool {
    &&& (result is Expired) <==> error is Expired
    &&& (result is Cancelled) <==> error is Cancelled
}

pub open spec fn native_request_wire_rule(
    request: NativeRefreshRequest, version: &str, result: NativeRequestWire,
) -> bool {
    match result {
        NativeRequestWire::Initialize { id, method, client_name, version: sent, experimental_api } => {
            &&& request == NativeRefreshRequest::Initialize { id }
            &&& method@ == "initialize"@
            &&& client_name@ == "cma_subscription_connection"@
            &&& sent@ == version@
            &&& !experimental_api
        },
        NativeRequestWire::Initialized { method } => {
            request is Initialized && method@ == "initialized"@
        },
        NativeRequestWire::ReadAccount { id, method, refresh_token } => {
            request == NativeRefreshRequest::ReadAccount { id } && method@ == "account/read"@ && refresh_token
        },
    }
}

pub open spec fn native_request_suffix_rule<E>(serialized: Result<(), E>, result: Result<u8, E>) -> bool {
    match result {
        Ok(suffix) => serialized is Ok && suffix == 10,
        Err(error) => serialized == Err(error),
    }
}

pub open spec fn native_opened_cache_rule(regular: Option<bool>, result: Result<(), SubscriptionError>) -> bool {
    &&& (result is Ok) <==> regular == Some(true)
    &&& (result is Err) ==> result == Err(SubscriptionError::InvalidAccount)
}

#[verifier::prophetic]
pub open spec fn native_cache_read_overflow_available<F: FnOnce(usize, usize) -> usize>(
    used: usize, observed: Result<usize, bool>, overflow: F,
) -> bool {
    match observed {
        Ok(count) => used as int + count as int > usize::MAX ==> overflow.requires((used, count)),
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn native_cache_read_step_rule<F: FnOnce(usize, usize) -> usize>(
    used: usize, observed: Result<usize, bool>, overflow: F, result: NativeCacheReadStep,
) -> bool {
    match result {
        NativeCacheReadStep::Finish => observed == Ok(0),
        NativeCacheReadStep::Advance(next) => {
            &&& observed is Ok
            &&& observed->Ok_0 > 0
            &&& used as int + observed->Ok_0 as int <= usize::MAX
                ==> next as int == used as int + observed->Ok_0 as int
            &&& used as int + observed->Ok_0 as int > usize::MAX
                ==> overflow.ensures((used, observed->Ok_0), next)
        },
        NativeCacheReadStep::Retry => observed == Err(true),
        NativeCacheReadStep::Refuse(error) => observed == Err(false) && error is Unavailable,
    }
}

pub open spec fn native_utf8_result_rule<T, E>(
    observed: Result<T, E>, result: Result<T, (E, SubscriptionError)>,
) -> bool {
    match result {
        Ok(text) => observed == Ok(text),
        Err((bytes, error)) => observed == Err(bytes) && error is Unavailable,
    }
}

pub open spec fn refresh_cache_error_rule<E>(
    observed: SubscriptionCacheDecodeFailure<E>, result: RefreshSourceFailure<SubscriptionError, E>,
) -> bool {
    match result {
        RefreshSourceFailure::Domain(error) => observed == SubscriptionCacheDecodeFailure::Account(error),
        RefreshSourceFailure::Source(error) => observed == SubscriptionCacheDecodeFailure::Refused(error),
    }
}

pub open spec fn initial_subscription_read_rule<T, E>(
    observed: Result<Option<T>, E>, result: Result<InitialSubscriptionRead<T>, E>,
) -> bool {
    match result {
        Ok(InitialSubscriptionRead::Existing(record)) => observed == Ok(Some(record)),
        Ok(InitialSubscriptionRead::Insert) => observed == Ok(None),
        Err(error) => observed == Err(error),
    }
}

pub open spec fn browser_problem_detail_rule(default: &str, guidance: Option<&str>, result: &str) -> bool {
    match guidance {
        Some(guidance) => result@ == guidance@,
        None => result@ == default@,
    }
}

pub open spec fn browser_subscription_decision_rule(
    service: &str, force: bool, result: Option<BrowserSubscriptionDecision>,
) -> bool {
    match result {
        None => service@ != "cma:codex-subscription"@,
        Some(BrowserSubscriptionDecision::Reconnect) => service@ == "cma:codex-subscription"@ && force,
        Some(BrowserSubscriptionDecision::Start) => service@ == "cma:codex-subscription"@ && !force,
    }
}

pub open spec fn browser_form_media_type() -> Seq<u8> {
    seq![97, 112, 112, 108, 105, 99, 97, 116, 105, 111, 110, 47, 120, 45, 119, 119, 119, 45, 102, 111, 114, 109, 45, 117, 114, 108, 101, 110, 99, 111, 100, 101, 100]
}

pub open spec fn browser_form_content_type_rule(content: Option<&[u8]>, result: bool) -> bool {
    result <==> match content {
        Some(bytes) => {
            let prefix = browser_form_media_type();
            &&& bytes@.len() >= prefix.len()
            &&& forall |at: int| 0 <= at < prefix.len() ==> #[trigger] bytes@[at] == prefix[at]
        },
        None => false,
    }
}

pub open spec fn runtime_subscription_read_rule<T, E>(
    observed: Result<Option<T>, E>, result: Result<T, RuntimeSubscriptionReadRefusal<E>>,
) -> bool {
    match result {
        Ok(record) => observed == Ok(Some(record)),
        Err(RuntimeSubscriptionReadRefusal::Missing) => observed == Ok(None),
        Err(RuntimeSubscriptionReadRefusal::Source(error)) => observed == Err(error),
    }
}

pub open spec fn optional_initial_repository_selection_rule<T>(
    initial: Option<(&str, &str, &T)>, selected: Option<(&str, &str)>, result: Option<&T>,
) -> bool {
    match (initial, selected) {
        (Some((initial_service, initial_connection, requirement)), Some((service, connection)))
            if service@ == initial_service@ && connection@ == initial_connection@ =>
                result == Some(requirement),
        _ => result is None,
    }
}

pub open spec fn access_request_read_rule<T>(
    observed: Result<T, AccessRequestReadError>, result: Result<T, ConnectionError>,
) -> bool {
    &&& (result is Ok) <==> (observed is Ok)
    &&& (result is Ok) ==> result->Ok_0 == observed->Ok_0
    &&& (result == Err(ConnectionError::NotFound)) <==> (observed == Err(AccessRequestReadError::NotFound))
    &&& (result == Err(ConnectionError::Changed)) <==> (observed == Err(AccessRequestReadError::Conflict))
    &&& (result == Err(ConnectionError::Forbidden)) <==> (observed == Err(AccessRequestReadError::Forbidden))
    &&& (result == Err(ConnectionError::Unavailable)) <==> (observed is Err
        && observed != Err(AccessRequestReadError::NotFound)
        && observed != Err(AccessRequestReadError::Conflict)
        && observed != Err(AccessRequestReadError::Forbidden))
}

pub open spec fn provenance_read_rule<T>(
    observed: Result<T, ProvenanceReadError>, result: Result<T, ConnectionError>,
) -> bool {
    &&& (result is Ok) <==> (observed is Ok)
    &&& (result is Ok) ==> result->Ok_0 == observed->Ok_0
    &&& (result == Err(ConnectionError::NotFound)) <==>
        (observed == Err(ProvenanceReadError::Missing) || observed == Err(ProvenanceReadError::InvalidCreation))
    &&& (result == Err(ConnectionError::Unavailable)) <==> (observed == Err(ProvenanceReadError::Unavailable))
}

pub open spec fn observed_repository_binding_rule(
    observed: &RepositoryBindingObservations,
    agent_generation: Option<u64>,
    sandbox_status: u8,
    source: ConnectionCredentialKind,
    selection: Option<BindingCandidate<'_>>,
    result: BindingProgress<'_>,
) -> bool {
    let eligible = agent_generation is Some
        && observed.runtime_generation == agent_generation
        && observed.scope_runtime_matches != Some(false)
        && !observed.operation_in_flight && observed.sandbox_valid
        && (source is Managed || source is ManagedConnection)
        && observed.credential_valid;
    let has_selection = selection is Some && selection->Some_0.service@ == "api-github"@;
    &&& !eligible ==> result is Unknown
    &&& (result is Unselected) <==> (eligible && !has_selection)
    &&& (eligible && has_selection) ==> {
        let chosen = selection->Some_0;
        let generation = observed.current_generation;
        let sandbox_active = sandbox_status == ACTIVE_SANDBOX_TARGET_TAG;
        let delivered = sandbox_active && observed.delivered && !observed.pending
            && generation == Some(observed.key_generation)
            && observed.generation_floor < observed.key_generation;
        let rotation_needed = observed.generation_floor > 0
            && (generation is None || generation->Some_0 <= observed.generation_floor);
        let scheduled = sandbox_active && (observed.pending || rotation_needed);
        binding_progress_rule(
            chosen.in_scope, chosen.connection,
            if delivered { generation } else { None }, chosen.revision, scheduled, result,
        )
    }
}

}
