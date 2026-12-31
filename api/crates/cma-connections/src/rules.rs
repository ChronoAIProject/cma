#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionError {
    Forbidden,
    SubscriptionCaller,
    NotFound,
    Invalid,
    Unavailable,
    Changed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures problem_rule(error, result)))]
pub fn problem(error: ConnectionError) -> (u16, &'static str, &'static str) {
    match error {
        ConnectionError::Forbidden => (
            403,
            "forbidden",
            "This account cannot connect services for this operation.",
        ),
        ConnectionError::SubscriptionCaller => (
            403,
            "subscription_sign_in_requires_external_caller",
            "Use the owner's browser or a personal agent key outside all of this owner's Sandboxes. The owner must confirm sign-in.",
        ),
        ConnectionError::NotFound => (
            404,
            "connection_target_not_found",
            "The selected sandbox, profile or session is no longer available.",
        ),
        ConnectionError::Invalid => (
            422,
            "invalid_connection_request",
            "This service is not required by the selected sandbox.",
        ),
        ConnectionError::Unavailable => (
            503,
            "connection_unavailable",
            "The connection could not be verified. Please try again.",
        ),
        ConnectionError::Changed => (
            409,
            "connection_changed",
            "This connection attempt has changed. Please reconnect to continue.",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Consent {
    Forbidden,
    SelectedServices,
    SkillCatalog,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_rule(owner_session, catalog, agent, agent_access, result)))]
pub fn consent(owner_session: bool, catalog: bool, agent: bool, agent_access: bool) -> Consent {
    if !owner_session || (catalog && (!agent || !agent_access)) {
        Consent::Forbidden
    } else if catalog {
        Consent::SkillCatalog
    } else {
        Consent::SelectedServices
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_selection_rule(required, force, subscription, result)))]
pub fn service_selection(required: bool, force: bool, subscription: bool) -> bool {
    required && (!force || subscription)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HandoffMode<T> {
    Hosted,
    Manual(Option<T>),
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HandoffPlan<T> {
    Hosted { read_code: bool },
    Manual { url: T, seconds: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_plan_rule(mode, service, result)))]
pub fn handoff_plan<T>(mode: HandoffMode<T>, service: &str) -> Option<HandoffPlan<T>> {
    match mode {
        HandoffMode::Hosted => Some(HandoffPlan::Hosted {
            read_code: service == "cma:codex-subscription",
        }),
        HandoffMode::Manual(Some(url)) => Some(HandoffPlan::Manual { url, seconds: 900 }),
        HandoffMode::Manual(None) | HandoffMode::Unknown => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_url_rule(https, has_user, has_password, result)))]
pub fn handoff_url(https: bool, has_user: bool, has_password: bool) -> bool {
    https && !has_user && !has_password
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_service_rule(service, resolved@, force, result)))]
pub fn select_browser_service(service: &str, resolved: &[&str], force: bool) -> bool {
    service_selection(
        contains_service(service, resolved),
        force,
        service == "cma:codex-subscription",
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_handoff_url_rule(scheme, username, password, result)))]
pub fn admit_browser_handoff_url(scheme: &str, username: &str, password: Option<&str>) -> bool {
    handoff_url(scheme == "https", !username.is_empty(), password.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requirement_path_rule(agent, has_active, result)))]
pub fn use_requirements_first(agent: bool, has_active: bool) -> bool {
    agent && !has_active
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionMetadata<T> {
    Skip,
    Read,
    Use(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_metadata_rule(ordered, ordinary_agent, satisfied, observed, result)))]
pub fn select_connection_metadata<T>(
    ordered: bool,
    ordinary_agent: bool,
    satisfied: bool,
    observed: Option<T>,
) -> Result<ConnectionMetadata<T>, ConnectionError> {
    if !ordered {
        return Err(ConnectionError::Unavailable);
    }
    if ordinary_agent && satisfied {
        return Ok(ConnectionMetadata::Skip);
    }
    Ok(match observed {
        Some(metadata) => ConnectionMetadata::Use(metadata),
        None => ConnectionMetadata::Read,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_mask_rule(service, active, satisfied, result)))]
pub fn mask_active_requirement(
    service: &str,
    active: Option<&str>,
    satisfied: Option<bool>,
) -> bool {
    match (active, satisfied) {
        (Some(active_id), Some(false)) => active_id == service,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_requirement_state_rule(reported, missing, service, active, satisfied, result)))]
pub fn project_requirement_state<T>(
    reported: T,
    missing: T,
    service: &str,
    active: Option<&str>,
    satisfied: Option<bool>,
) -> T {
    if mask_active_requirement(service, active, satisfied) {
        missing
    } else {
        reported
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowMode {
    Hosted,
    Manual,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RowLabels<'a> {
    pub display_name: &'a str,
    pub kind: &'static str,
    pub connection_mode: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures row_labels_rule(service, provider_name, model, mode, result)))]
pub fn connection_row_labels<'a>(
    service: &str,
    provider_name: Option<&'a str>,
    model: bool,
    mode: RowMode,
) -> RowLabels<'a> {
    let display_name = if service == "cma:codex-subscription" {
        "My Codex subscription"
    } else if service == "chrono-llm-public" {
        "Chrono LLM (public)"
    } else {
        provider_name.unwrap_or("Required NyxID service")
    };
    RowLabels {
        display_name,
        kind: if model { "codex" } else { "nyxid" },
        connection_mode: match mode {
            RowMode::Hosted => "hosted",
            RowMode::Manual => "manual",
            RowMode::Unknown => "unknown",
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_subscription_intent_rule(active, services@, metadata@, result)))]
pub fn active_subscription_intent<'a>(
    active: Option<(&str, &'a str)>,
    services: &[&str],
    metadata: &[&str],
) -> Result<Option<&'a str>, ConnectionError> {
    if !valid_provider_metadata(services, metadata) {
        return Err(ConnectionError::Unavailable);
    }
    match active {
        Some((service, intent)) if service == "cma:codex-subscription" => {
            if contains_service(service, services) {
                Ok(Some(intent))
            } else {
                Err(ConnectionError::Invalid)
            }
        }
        _ => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancel_subscription_intent_rule(active, services@, result)))]
pub fn cancel_subscription_intent<'a>(
    active: Option<(&str, &'a str)>,
    services: &[&str],
) -> Result<Option<&'a str>, ConnectionError> {
    match active {
        Some((service, intent)) if contains_service(service, services) => {
            if service == "cma:codex-subscription" {
                Ok(Some(intent))
            } else {
                Ok(None)
            }
        }
        _ => Err(ConnectionError::Invalid),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authorization_recovery_rule(available, kinds@, result)))]
pub fn authorization_recovery(available: bool, kinds: &[&str]) -> Option<bool> {
    if available && contains_service("nyxid", kinds) {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures intent_rule(bytes, control, result)))]
pub fn valid_intent(bytes: usize, control: bool) -> bool {
    bytes > 0 && bytes <= 256 && !control
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PendingState {
    Keep,
    Expired,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginFailure {
    Expired,
    Cancelled,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_login_rule(observed, result)))]
pub fn completed_login<T>(observed: Result<(T, bool), LoginFailure>) -> Result<T, LoginFailure> {
    match observed {
        Ok((cache, true)) => Ok(cache),
        Ok((_, false)) => Err(LoginFailure::Failed),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observe_login_rule(pending, expired, stale, result)))]
pub fn observe_login(pending: bool, expired: bool, stale: bool) -> PendingState {
    if !pending {
        PendingState::Keep
    } else if expired {
        PendingState::Expired
    } else if stale {
        PendingState::Failed
    } else {
        PendingState::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_heartbeat_rule(pending, expired, heartbeat_nanos, result)))]
pub fn observe_login_heartbeat(
    pending: bool,
    expired: bool,
    heartbeat_nanos: Option<u128>,
) -> PendingState {
    let stale = match heartbeat_nanos {
        Some(age) => age > 60_000_000_000,
        None => false,
    };
    observe_login(pending, expired, stale)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PENDING_LOGIN_TAG: u8 = 0;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_login_tag_rule(state, result)))]
pub fn is_pending_login_tag(state: u8) -> bool {
    state == PENDING_LOGIN_TAG
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_clock_nanos_rule(before_epoch, seconds, nanos, result)))]
pub fn login_clock_nanos(before_epoch: bool, seconds: u64, nanos: u32) -> i128 {
    let magnitude = seconds as i128 * 1_000_000_000 + nanos as i128;
    if before_epoch { -magnitude } else { magnitude }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timed_login_rule(state, now, deadline, heartbeat_nanos, result)))]
pub fn observe_timed_login(
    state: u8,
    now: i128,
    deadline: i128,
    heartbeat_nanos: Option<u128>,
) -> PendingState {
    observe_login_heartbeat(is_pending_login_tag(state), now >= deadline, heartbeat_nanos)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owns_pending_rule(matches_intent, pending, result)))]
pub fn owns_pending(matches_intent: bool, pending: bool) -> bool {
    matches_intent && pending
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_revision_rule(revision, result)))]
pub fn subscription_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_record_owner_rule(expected, observed, result)))]
pub fn subscription_record_owner(expected: &str, observed: Option<&str>) -> bool {
    match observed {
        Some(owner) => owner == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SubscriptionReadRefusal<E> {
    Store(E),
    SignInRequired,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_record_selection_rule(observed, owner_matches, result)))]
pub fn select_subscription_record<T, E>(
    observed: Result<Option<T>, E>,
    owner_matches: bool,
) -> Result<T, SubscriptionReadRefusal<E>> {
    match observed {
        Err(error) => Err(SubscriptionReadRefusal::Store(error)),
        Ok(Some(record)) if owner_matches => Ok(record),
        Ok(_) => Err(SubscriptionReadRefusal::SignInRequired),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SubscriptionWrite {
    Committed,
    Reread,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_write_rule(observed, result)))]
pub fn subscription_write<E>(observed: Result<bool, E>) -> Result<SubscriptionWrite, E> {
    match observed {
        Ok(true) => Ok(SubscriptionWrite::Committed),
        Ok(false) => Ok(SubscriptionWrite::Reread),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires revision == u64::MAX ==> overflow.requires((revision,)),
    ensures candidate_revision_rule(revision, overflow, result)
))]
pub fn candidate_revision<F: FnOnce(u64) -> u64>(revision: u64, overflow: F) -> u64 {
    match subscription_revision(revision) {
        Some(revision) => revision,
        None => overflow(revision),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_cas_budget_rule(result)))]
pub fn subscription_cas_budget() -> u8 {
    16
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures take_subscription_attempt_rule(*old(remaining), *final(remaining), result)))]
pub fn take_subscription_attempt(remaining: &mut u8) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expired_write_rule(expired, writes_expiry, result)))]
pub fn refuses_expired_write(expired: bool, writes_expiry: bool) -> bool {
    expired && !writes_expiry
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures
    *final(heartbeat) == observed_at,
    login_update_rule(*old(state), *old(cache), *old(lease), new_state, new_cache, *final(state), *final(cache), *final(lease)),
))]
pub fn apply_login_update<S, C, L, T>(
    heartbeat: &mut T,
    state: &mut S,
    cache: &mut Option<C>,
    lease: &mut Option<L>,
    observed_at: T,
    new_state: Option<S>,
    new_cache: Option<C>,
) {
    *heartbeat = observed_at;
    if let Some(new_state) = new_state {
        *state = new_state;
    }
    if let Some(new_cache) = new_cache {
        *cache = Some(new_cache);
        *lease = None;
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_expiry_rule(remaining, result)))]
pub fn usable_token(remaining: Option<u128>) -> bool {
    match remaining {
        Some(nanos) => nanos > 120_000_000_000,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reusable_rule(usable, forced, refreshed, result)))]
pub fn reusable_token(usable: bool, forced: bool, refreshed: bool) -> bool {
    usable && (!forced || refreshed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_authority_rule(current_incarnation, claimed_incarnation, current_holder, claimed_holder, result)))]
pub fn owns_refresh(
    current_incarnation: &str,
    claimed_incarnation: &str,
    current_holder: Option<&str>,
    claimed_holder: Option<&str>,
) -> bool {
    match (current_holder, claimed_holder) {
        (Some(current), Some(claimed)) => {
            current_incarnation == claimed_incarnation && current == claimed
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_wait_rule(lease, result)))]
pub fn wait_for_refresh(lease: Option<(i128, i128)>) -> bool {
    match lease {
        Some((now, expiry)) => expiry > now,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivered_generation_rule(active, delivered, pending, generation, floor, current, result)))]
pub fn delivered_generation(
    active: bool,
    delivered: bool,
    pending: bool,
    generation: u64,
    floor: u64,
    current: u64,
) -> bool {
    active && delivered && !pending && generation > floor && generation == current
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applying_binding_rule(revision, scheduled, result)))]
pub fn applying_binding(revision: u64, scheduled: bool) -> bool {
    revision > 0 && scheduled
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures escaped_width_rule(byte, result)))]
pub fn escaped_width(byte: u8) -> usize {
    match byte {
        b'"' | b'\\' | b'\x08' | b'\t' | b'\n' | b'\x0c' | b'\r' => 2,
        0..=0x1f => 6,
        _ => 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sum_rule(parts@, result)))]
pub fn checked_size(parts: &[usize]) -> Option<usize> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(parts@.skip(0) =~= parts@);
    }
    let mut total = 0usize;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= parts.len(),
            total as int + bytes_sum(parts@.skip(index as int)) as int == bytes_sum(parts@) as int,
        decreases parts.len() - index,
    ))]
    while index < parts.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let suffix = parts@.skip(index as int);
            assert(suffix.drop_first() =~= parts@.skip(index as int + 1));
            assert(suffix.first() == parts@[index as int]);
            assert(bytes_sum(suffix) == parts@[index as int] as nat
                + bytes_sum(parts@.skip(index as int + 1)));
        }
        let Some(next) = total.checked_add(parts[index]) else {
            return None;
        };
        total = next;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(parts@.skip(index as int).len() == 0);
    }
    Some(total)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
#[allow(dead_code, reason = "native refresh request qualification pending")]
pub enum NativeRefreshRequest {
    Initialize { id: u64 },
    Initialized,
    ReadAccount { id: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_escaped_bytes_rule(bytes@, result)))]
pub fn native_escaped_bytes(bytes: &[u8]) -> Option<usize> {
    let mut size = 0u128;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(),
            size as int == json_escaped_bytes(bytes@.take(index as int)),
            size as int <= 6 * index as int,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.take(index as int + 1).drop_last() =~= bytes@.take(index as int));
            assert(bytes@.take(index as int + 1).last() == bytes@[index as int]);
        }
        size += escaped_width(bytes[index]) as u128;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.take(index as int) =~= bytes@);
    }
    if size <= usize::MAX as u128 {
        Some(size as usize)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_request_bytes_rule(request, version@, result)))]
pub fn native_request_bytes(request: NativeRefreshRequest, version: &[u8]) -> Option<usize> {
    const INITIALIZE_FIXED: &[u8; 146] = br#"{"id":,"method":"initialize","params":{"clientInfo":{"name":"cma_subscription_connection","version":""},"capabilities":{"experimentalApi":false}}}"#;
    const READ_ACCOUNT_FIXED: &[u8; 62] =
        br#"{"id":,"method":"account/read","params":{"refreshToken":true}}"#;
    const INITIALIZED_BYTES: &[u8; 24] = br#"{"method":"initialized"}"#;
    const U64_DIGITS: usize = 20;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(bytes_sum, 5);
    }
    match request {
        NativeRefreshRequest::Initialize { .. } => match native_escaped_bytes(version) {
            Some(escaped) => checked_size(&[INITIALIZE_FIXED.len(), U64_DIGITS, escaped, 1]),
            None => None,
        },
        NativeRefreshRequest::Initialized => checked_size(&[INITIALIZED_BYTES.len(), 1]),
        NativeRefreshRequest::ReadAccount { .. } => {
            checked_size(&[READ_ACCOUNT_FIXED.len(), U64_DIGITS, 1])
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires *old(used) <= old(output)@.len(),
    ensures native_request_write_rule(old(output)@, final(output)@, *old(used), *final(used), bytes@, result),
))]
pub fn write_native_request(output: &mut [u8], used: &mut usize, bytes: &[u8]) -> Option<usize> {
    let start = *used;
    if bytes.len() > output.len() - start {
        return None;
    }
    let end = start + bytes.len();
    output[start..end].copy_from_slice(bytes);
    *used = end;
    Some(bytes.len())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allocation_bytes_rule(total as int, result)))]
pub fn allocation_bytes(total: u128) -> Option<usize> {
    if total <= u32::MAX as u128 {
        Some(total as usize)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecordCopySizes {
    pub shared_owner: usize,
    pub owner: usize,
    pub incarnation: usize,
    pub cache: usize,
    pub intent: usize,
    pub login_id: usize,
    pub verification_url: usize,
    pub user_code: usize,
    pub worker: usize,
    pub holder: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures record_copy_bytes_rule(sizes, result)))]
pub fn record_copy_bytes(sizes: &RecordCopySizes) -> Option<usize> {
    allocation_bytes(
        sizes.shared_owner as u128
            + sizes.owner as u128
            + sizes.incarnation as u128
            + sizes.cache as u128
            + sizes.intent as u128
            + sizes.login_id as u128
            + sizes.verification_url as u128
            + sizes.user_code as u128
            + sizes.worker as u128
            + sizes.holder as u128,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires refresh_replacement_measure_available(change, measure),
    ensures refresh_replacement_bytes_rule(change, measure, result),
))]
pub fn refresh_replacement_bytes<'a, T, D, F: FnOnce(&'a T) -> usize>(
    change: &RecordChange<'a, T, D>,
    measure: F,
) -> usize {
    match change {
        RecordChange::Claim { holder, .. } => holder.len(),
        RecordChange::Finish(CacheUpdate::Replace(cache)) => measure(*cache),
        RecordChange::Finish(CacheUpdate::Clear | CacheUpdate::Keep) => 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_candidate_bytes_rule(source_copy, replacement, result)))]
pub fn refresh_candidate_bytes(source_copy: usize, replacement: usize) -> Option<usize> {
    allocation_bytes(source_copy as u128 + replacement as u128)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_read_bytes_rule(limit, owner, result)))]
pub fn retained_read_bytes(limit: usize, owner: usize) -> Option<usize> {
    allocation_bytes(limit as u128 + 1 + owner as u128)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_output_bytes_rule(capacity, owner, result)))]
pub fn request_output_bytes(capacity: usize, owner: usize) -> Option<usize> {
    allocation_bytes(capacity as u128 + owner as u128)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_encoding_bytes_rule(output, word, result)))]
pub fn request_encoding_bytes(output: usize, word: usize) -> Option<usize> {
    // Eight words cover serde_json's boxed ErrorImpl: its tag, largest code
    // payload and two positions. Only the payload-free IO kind is reachable.
    allocation_bytes(output as u128 + 8 * word as u128)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CacheDecodeSizeError {
    Layout,
    Total,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_decode_bytes_rule(bytes, word, owner, result)))]
pub fn cache_decode_bytes(
    bytes: usize,
    word: usize,
    owner: usize,
) -> Result<usize, CacheDecodeSizeError> {
    let bytes = bytes as u128;
    // A diagnostic may escape an entire input at up to ten bytes per byte
    // plus 128 bytes of context. Growth and shrinking may overlap.
    let diagnostic = 3 * (10 * bytes + 128);
    // This is the largest of the original checked layout terms, including
    // their intermediate values. Keep its overflow distinct from the sum.
    if diagnostic > usize::MAX as u128 {
        return Err(CacheDecodeSizeError::Layout);
    }
    // Three copies of strings, two overlapping scratch buffers for each
    // parser, rounded Base64 output, 64 KiB of numeric fallback scratch, and
    // two eight-word diagnostic error boxes can coexist.
    let total = 3 * bytes
        + 6 * (bytes + 8)
        + bytes
        + 3
        + 65_536
        + diagnostic
        + 16 * word as u128
        + owner as u128;
    match allocation_bytes(total) {
        Some(total) => Ok(total),
        None => Err(CacheDecodeSizeError::Total),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeSubscriptionAccess {
    Revoked,
    Rejected,
    ReadAgent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_subscription_rule(erasing, owns_credentials, status, bound_runtime, requested_runtime, result)))]
pub fn runtime_subscription_access(
    erasing: bool,
    owns_credentials: bool,
    status: &str,
    bound_runtime: Option<&str>,
    requested_runtime: &str,
) -> RuntimeSubscriptionAccess {
    if erasing {
        return RuntimeSubscriptionAccess::Revoked;
    }
    let blocked =
        status == "paused" || status == "failed" || status == "retiring" || status == "retired";
    let bound = match bound_runtime {
        Some(actual) => actual == requested_runtime,
        None => false,
    };
    if !owns_credentials || blocked || !bound {
        RuntimeSubscriptionAccess::Rejected
    } else {
        RuntimeSubscriptionAccess::ReadAgent
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_agent_rule(owner, sandbox_owner, agent_sandbox, sandbox, live, result)))]
pub fn runtime_agent_matches(
    owner: &str,
    sandbox_owner: &str,
    agent_sandbox: &str,
    sandbox: &str,
    live: bool,
) -> bool {
    live && owner == sandbox_owner && agent_sandbox == sandbox
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_match_rule(observed, expected, result)))]
pub fn account_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewed_cache_rule(previous, renewed, usable, result)))]
pub fn accept_renewed_cache(previous: &str, renewed: &str, usable: bool) -> bool {
    usable && account_matches(renewed, previous)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConsentGrant {
    Only(&'static str),
    ResolvedExcept(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grant_rule(consent, result)))]
pub fn consent_grant(consent: Consent) -> Option<ConsentGrant> {
    match consent {
        Consent::Forbidden => None,
        Consent::SkillCatalog => Some(ConsentGrant::Only("ornn-api")),
        Consent::SelectedServices => Some(ConsentGrant::ResolvedExcept("cma:codex-subscription")),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_consent_grant_rule(
    session, subject, catalog, agent, agent_access, result
)))]
pub fn browser_consent_grant(
    session: Option<&str>,
    subject: &str,
    catalog: bool,
    agent: bool,
    agent_access: bool,
) -> Option<ConsentGrant> {
    let owns_session = matches!(session, Some(owner) if owner == subject);
    consent_grant(consent(owns_session, catalog, agent, agent_access))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_consent_services_rule(
    grant, resolved@, result@
)))]
pub fn browser_consent_services<'a>(grant: ConsentGrant, resolved: &[&'a str]) -> Vec<&'a str> {
    let mut selected = Vec::new();
    let excluded = match grant {
        ConsentGrant::Only(service) => {
            selected.push(service);
            return selected;
        }
        ConsentGrant::ResolvedExcept(excluded) => excluded,
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= resolved.len(),
            selected@ == consent_service_prefix(resolved@, excluded, index as nat),
        decreases resolved.len() - index,
    ))]
    while index < resolved.len() {
        let service = resolved[index];
        if scoped_consent_includes(service, excluded) {
            selected.push(service);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(selected@ == consent_service_prefix(resolved@, excluded, index as nat + 1));
        }
        index += 1;
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_observation_rule(approval, access_target, result)))]
pub fn observe_repository_accounts(approval: bool, access_target: bool) -> bool {
    approval && access_target
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_actions_rule(inventory, scope_enabled, observe_accounts, result)))]
pub fn repository_actions(
    inventory: bool,
    scope_enabled: bool,
    observe_accounts: bool,
) -> (bool, bool) {
    (inventory && scope_enabled, inventory && observe_accounts)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_port_rule(port, scope_enabled, requested_scope, result)))]
pub fn repository_port<T>(
    port: Option<&T>,
    scope_enabled: bool,
    requested_scope: bool,
) -> Result<&T, ConnectionError> {
    match port {
        Some(port) if !requested_scope || scope_enabled => Ok(port),
        _ => Err(ConnectionError::NotFound),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryScope<'a, T> {
    Inventory(T),
    Exact { id: &'a str, operation: T },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_scope_rule(operation, id, result)))]
pub fn repository_scope<T>(
    operation: Option<T>,
    id: Option<&str>,
) -> Result<Option<RepositoryScope<'_, T>>, ConnectionError> {
    match (operation, id) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(ConnectionError::Invalid),
        (Some(operation), None) => Ok(Some(RepositoryScope::Inventory(operation))),
        (Some(operation), Some(id)) => Ok(Some(RepositoryScope::Exact { id, operation })),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeLoginCompletion {
    InvalidAccount,
    SignInRequired,
    ReadCache,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_completion_rule(observed, expected, success, result)))]
pub fn native_completion(observed: &str, expected: &str, success: bool) -> NativeLoginCompletion {
    if observed != expected {
        NativeLoginCompletion::InvalidAccount
    } else if !success {
        NativeLoginCompletion::SignInRequired
    } else {
        NativeLoginCompletion::ReadCache
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures device_code_rule(code@, result)))]
pub fn valid_device_code(code: &[u8]) -> bool {
    if code.is_empty() || code.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= code.len(),
            forall |prior: int| 0 <= prior < index ==> device_byte(#[trigger] code@[prior]),
        decreases code.len() - index,
    ))]
    while index < code.len() {
        let byte = code[index];
        if !(matches!(byte, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-')) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures terminate_frame_rule(old(bytes)@, final(bytes)@)))]
pub fn terminate_frame(bytes: &mut Vec<u8>) {
    bytes.push(b'\n');
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_rule(size, limit, tail, result)))]
pub fn valid_native_frame(size: u64, limit: u64, tail: Option<u8>) -> bool {
    size > 0 && size <= limit && tail == Some(b'\n')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_start_rule(usable, admitted, result)))]
pub fn begin_native_frame_read<T>(usable: bool, admitted: T) -> Option<T> {
    if usable { Some(admitted) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_remaining_rule(buffer@, used, result)))]
pub fn native_frame_remaining(buffer: &[u8], used: usize) -> Option<usize> {
    if used < buffer.len() { Some(buffer.len() - used) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeFrameAfter {
    Poll,
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeFrameAdvance {
    End,
    Consume { count: usize, after: NativeFrameAfter },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires *old(used) <= old(buffer)@.len(),
    ensures native_frame_append_rule(old(buffer)@, final(buffer)@, *old(used), *final(used), available@, result),
))]
pub fn append_native_frame_prefix(
    buffer: &mut [u8],
    used: &mut usize,
    available: &[u8],
) -> NativeFrameAdvance {
    let (count, complete) = native_frame_chunk(available, buffer.len() - *used);
    match write_native_request(buffer, used, &available[..count]) {
        Some(0) | None => NativeFrameAdvance::End,
        Some(count) => NativeFrameAdvance::Consume {
            count,
            after: if complete { NativeFrameAfter::Complete } else { NativeFrameAfter::Poll },
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures written_frame_rule(buffer@, used, limit, result)))]
pub fn validate_written_frame(buffer: &[u8], used: usize, limit: usize) -> bool {
    if used == 0 || used > buffer.len() {
        return false;
    }
    valid_native_frame(used as u64, limit as u64, Some(buffer[used - 1]))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_chunk_rule(available@, remaining, result)))]
pub fn native_frame_chunk(available: &[u8], remaining: usize) -> (usize, bool) {
    let limit = if available.len() < remaining {
        available.len()
    } else {
        remaining
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= limit,
            limit as int == native_frame_chunk_limit(available@, remaining),
            forall |i: int| 0 <= i < index ==> available@[i] != 10u8,
        decreases limit - index,
    ))]
    while index < limit {
        if available[index] == b'\n' {
            return (index + 1, true);
        }
        index += 1;
    }
    (limit, false)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_owner_rule(person, requester, result)))]
pub fn creation_owner_matches(person: Option<&str>, requester: &str) -> bool {
    match person {
        Some(owner) => owner == requester,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures prerequisite_rows_rule(expected@, rows@, accepted)))]
pub fn prerequisite_rows_match(expected: &[&str], rows: &[&str]) -> bool {
    valid_provider_metadata(expected, rows) && includes_baseline(expected, rows)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_match_rule(stored, requested, result)))]
pub fn same_login(stored: &str, requested: &str) -> bool {
    stored == requested
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_replay_rule(pending, requested, result)))]
pub fn login_replay<'a, T>(pending: Option<(&str, &'a T)>, requested: &str) -> Option<&'a T> {
    match pending {
        Some((intent, login)) if same_login(intent, requested) => Some(login),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LoginStartCas {
    StartWorker,
    ReadWinner,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_start_cas_rule(written, result)))]
pub fn login_start_cas<E>(written: Result<bool, E>) -> Result<LoginStartCas, E> {
    match written {
        Ok(true) => Ok(LoginStartCas::StartWorker),
        Ok(false) => Ok(LoginStartCas::ReadWinner),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingProgress<'a> {
    Unknown,
    Unselected,
    Applying {
        connection: &'a str,
        revision: u64,
    },
    Applied {
        connection: &'a str,
        revision: u64,
        generation: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingSandbox {
    pub runtime_matches: bool,
    pub operation_in_flight: bool,
    pub valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingSelection<'a> {
    pub connection: &'a str,
    pub in_scope: bool,
    pub confirmed_generation: Option<u64>,
    pub revision: u64,
    pub rotation_scheduled: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_binding_rule(sandbox, managed, credential_valid, selection, result)))]
pub fn repository_binding<'a>(
    sandbox: BindingSandbox,
    managed: bool,
    credential_valid: bool,
    selection: Option<BindingSelection<'a>>,
) -> BindingProgress<'a> {
    if !sandbox.runtime_matches
        || sandbox.operation_in_flight
        || !sandbox.valid
        || !managed
        || !credential_valid
    {
        return BindingProgress::Unknown;
    }
    match selection {
        None => BindingProgress::Unselected,
        Some(selected) => binding_progress(
            selected.in_scope,
            selected.connection,
            selected.confirmed_generation,
            selected.revision,
            selected.rotation_scheduled,
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_progress_rule(scope_matches, connection, confirmed, revision, scheduled, result)))]
pub fn binding_progress(
    scope_matches: bool,
    connection: &str,
    confirmed: Option<u64>,
    revision: u64,
    scheduled: bool,
) -> BindingProgress<'_> {
    if !scope_matches {
        return BindingProgress::Unknown;
    }
    match confirmed {
        Some(generation) => BindingProgress::Applied {
            connection,
            revision,
            generation,
        },
        None if applying_binding(revision, scheduled) => BindingProgress::Applying {
            connection,
            revision,
        },
        None => BindingProgress::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_runtime_rule(provisioned, agent, scope, result)))]
pub fn binding_runtime_matches(
    provisioned: Option<u64>,
    agent: Option<u64>,
    scope: Option<bool>,
) -> bool {
    provisioned.is_some() && provisioned == agent && scope != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CacheUpdate<'a, T> {
    Replace(&'a T),
    Clear,
    Keep,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecordChange<'a, T, D> {
    Claim { holder: &'a str, lease_lifetime: D },
    Finish(CacheUpdate<'a, T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct SubscriptionRecord<O, I, C, P, L> {
    pub owner: O,
    pub incarnation: I,
    pub revision: u64,
    pub cache: Option<C>,
    pub pending: Option<P>,
    pub refresh_lease: Option<L>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct PendingLogin<I, D, T, W, S> {
    pub intent: I,
    pub device: D,
    pub expires_at: T,
    pub heartbeat_at: T,
    pub worker: W,
    pub state: S,
}

pub type LoginRecord<O, I, C, A, D, T, W, S, L> =
    SubscriptionRecord<O, I, C, PendingLogin<A, D, T, W, S>, L>;
pub type LoginUpdate<O, I, C, A, D, T, W, S, L> = Option<LoginRecord<O, I, C, A, D, T, W, S, L>>;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_cache_rule(outcome, result)))]
pub fn refresh_cache_update<T>(
    outcome: Result<&T, Option<SubscriptionError>>,
) -> CacheUpdate<'_, T> {
    match outcome {
        Ok(cache) => CacheUpdate::Replace(cache),
        Err(Some(error)) if subscription_sign_in_required(error) => CacheUpdate::Clear,
        Err(_) => CacheUpdate::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshPublication<T, E> {
    Committed(Result<T, E>),
    Retry(Result<T, E>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_publication_rule(written, outcome, result)))]
pub fn refresh_publication<T, E>(
    written: Result<bool, E>,
    outcome: Result<T, E>,
) -> Result<RefreshPublication<T, E>, E> {
    match written {
        Ok(true) => Ok(RefreshPublication::Committed(outcome)),
        Ok(false) => Ok(RefreshPublication::Retry(outcome)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        refresh_candidate_available(change, new_lease, copy),
        source.revision == u64::MAX ==> overflow.requires((source.revision,)),
    ensures refresh_record_rule(source, change, overflow, new_lease, copy, result)
))]
pub fn build_refresh_record<'a, O, I, C, P, L, D, Overflow, MakeLease, CopyCache>(
    mut source: SubscriptionRecord<O, I, C, P, L>,
    change: RecordChange<'a, C, D>,
    overflow: Overflow,
    new_lease: MakeLease,
    copy: CopyCache,
) -> SubscriptionRecord<O, I, C, P, L>
where
    Overflow: FnOnce(u64) -> u64,
    MakeLease: FnOnce(&'a str, D) -> L,
    CopyCache: FnOnce(&'a C) -> C,
{
    source.revision = candidate_revision(source.revision, overflow);
    apply_refresh_record_fields(
        &mut source.cache,
        &mut source.refresh_lease,
        change,
        new_lease,
        copy,
    );
    source
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires source.revision == u64::MAX ==> overflow.requires((source.revision,)),
    ensures enrollment_record_rule(source, pending, overflow, result)
))]
pub fn build_login_record<O, I, C, P, L, F: FnOnce(u64) -> u64>(
    mut source: SubscriptionRecord<O, I, C, P, L>,
    pending: P,
    overflow: F,
) -> SubscriptionRecord<O, I, C, P, L> {
    source.revision = candidate_revision(source.revision, overflow);
    source.pending = Some(pending);
    source
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires (source.pending is Some && source.revision == u64::MAX)
        ==> overflow.requires((source.revision,)),
    ensures login_record_update_rule(source, observed_at, state, cache, overflow, result)
))]
pub fn build_login_update<O, I, C, A, D, T, W, S, L, F: FnOnce(u64) -> u64>(
    mut source: LoginRecord<O, I, C, A, D, T, W, S, L>,
    observed_at: T,
    state: Option<S>,
    cache: Option<C>,
    overflow: F,
) -> LoginUpdate<O, I, C, A, D, T, W, S, L> {
    let mut login = source.pending?;
    apply_login_update(
        &mut login.heartbeat_at,
        &mut login.state,
        &mut source.cache,
        &mut source.refresh_lease,
        observed_at,
        state,
        cache,
    );
    source.pending = Some(login);
    source.revision = candidate_revision(source.revision, overflow);
    Some(source)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_agent_rule(owner, caller, live, stopping, result)))]
pub fn scope_agent_matches(owner: &str, caller: &str, live: bool, stopping: bool) -> bool {
    live && !stopping && owner == caller
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_sandbox_rule(owner, caller, sandbox, agent_sandbox, retired, managed, result)))]
pub fn scope_sandbox_matches(
    owner: &str,
    caller: &str,
    sandbox: &str,
    agent_sandbox: &str,
    retired: bool,
    managed: bool,
) -> bool {
    owner == caller && sandbox == agent_sandbox && !retired && managed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TargetCapability {
    CreateSandbox,
    UseOwnSandboxes,
    AnyConnection,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_capability_rule(required, create, use_own, launch, result)))]
pub fn target_capability(
    required: TargetCapability,
    create: bool,
    use_own: bool,
    launch: bool,
) -> Result<(), ConnectionError> {
    let allowed = match required {
        TargetCapability::CreateSandbox => create,
        TargetCapability::UseOwnSandboxes => use_own,
        TargetCapability::AnyConnection => create || use_own || launch,
    };
    if allowed {
        Ok(())
    } else {
        Err(ConnectionError::Forbidden)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visible_target_rule(owner, caller, active, public, result)))]
pub fn visible_target(owner: &str, caller: &str, active: bool, public: bool) -> bool {
    active && (owner == caller || public)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchGrantSource<S, T, R> {
    Sandbox(S),
    Profile { trigger: T, revision: R },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_grant_source_rule(sandbox, trigger, revision, result)))]
pub fn launch_grant_source<S, T, R>(
    sandbox: Option<S>,
    trigger: T,
    revision: R,
) -> LaunchGrantSource<S, T, R> {
    match sandbox {
        Some(sandbox) => LaunchGrantSource::Sandbox(sandbox),
        None => LaunchGrantSource::Profile { trigger, revision },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unique_selection_rule(services@, result)))]
pub fn unique_selected_services(services: &[&str]) -> bool {
    valid_provider_metadata(services, services)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unmanaged_prerequisite_rule(valid, present, result)))]
pub fn unmanaged_prerequisite(valid: bool, present: bool) -> bool {
    valid && present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_prerequisite_rule(rows@, result@)))]
pub fn missing_prerequisites<'a, T>(rows: &[(&'a T, bool)]) -> Vec<&'a T> {
    let mut missing = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), missing@ == missing_services(rows@, index as nat),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let (service, needed) = rows[index];
        if needed {
            missing.push(service);
        }
        index += 1;
    }
    missing
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryScopeStatus {
    Satisfied,
    NeedsConnection,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryScopeRefusal<T> {
    NeedsConnection(T),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_prerequisite_rule(status, service, result)))]
pub fn repository_scope_prerequisite<T>(
    status: RepositoryScopeStatus,
    service: T,
) -> Result<(), RepositoryScopeRefusal<T>> {
    match status {
        RepositoryScopeStatus::Satisfied => Ok(()),
        RepositoryScopeStatus::NeedsConnection => {
            Err(RepositoryScopeRefusal::NeedsConnection(service))
        }
        RepositoryScopeStatus::Unavailable => Err(RepositoryScopeRefusal::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures service_membership_rule(service, services@, result)))]
pub fn contains_service(service: &str, services: &[&str]) -> bool {
    first_service_index(service, services).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_service_index_rule(service, services@, result)))]
pub fn first_service_index(service: &str, services: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= services.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] services@[i])@ != service@,
        decreases services.len() - index,
    ))]
    while index < services.len() {
        if services[index] == service {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(services@[index as int]@ == service@); }
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures baseline_rule(baseline@, selected@, result)))]
pub fn includes_baseline(baseline: &[&str], selected: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= baseline.len(),
            forall |i: int| 0 <= i < index ==> service_selected(#[trigger] baseline@[i], selected@),
        decreases baseline.len() - index,
    ))]
    while index < baseline.len() {
        if !contains_service(baseline[index], selected) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!service_selected(baseline@[index as int], selected@)); }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_consent_rule(service, excluded, result)))]
pub fn scoped_consent_includes(service: &str, excluded: &str) -> bool {
    service != excluded
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_service_retention_rule(services@, excluded, result@)))]
pub fn scope_service_retention(services: &[&str], excluded: &str) -> Vec<bool> {
    let mut flags = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= services.len(),
            flags@.len() == index,
            forall |i: int| 0 <= i < index ==> flags@[i] == ((#[trigger] services@[i])@ != excluded@),
        decreases services.len() - index,
    ))]
    while index < services.len() {
        flags.push(scoped_consent_includes(services[index], excluded));
        index += 1;
    }
    flags
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NATIVE_CACHE_BYTES: u64 = 128 * 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cache_length_rule(length, result)))]
pub fn native_cache_length_fits(length: usize) -> bool {
    length <= NATIVE_CACHE_BYTES as usize
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cache_identity_rule(refresh_nonblank, id_nonblank, account_size, account_control, result)))]
pub fn valid_native_cache_identity(
    refresh_nonblank: bool,
    id_nonblank: bool,
    account_size: usize,
    account_control: bool,
) -> bool {
    refresh_nonblank && id_nonblank && account_size > 0 && account_size <= 256 && !account_control
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cache_payload_rule(parts, result)))]
pub fn native_cache_payload(parts: [Option<&str>; 4]) -> Option<&str> {
    match parts {
        [Some(_), Some(payload), Some(_), None] => Some(payload),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cache_file_rule(regular, length, links, mode, result)))]
pub fn valid_cache_file(regular: bool, length: u64, links: u64, mode: u32) -> bool {
    let private = mode & 0o077 == 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(private == (mode % 64 == 0)) by (bit_vector)
            requires private == (mode & 0o077 == 0);
    }
    regular_single_link(regular, links) && length <= NATIVE_CACHE_BYTES && private
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures regular_single_link_rule(regular, links, result)))]
pub fn regular_single_link(regular: bool, links: u64) -> bool {
    regular && links == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cache_custody_rule(home_local, attachment_local, result)))]
pub fn native_cache_custody_matches(home_local: bool, attachment_local: bool) -> bool {
    home_local && attachment_local
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consume_owned_read_rule(*old(slot), *final(slot), result)))]
pub fn consume_owned_read<T>(slot: &mut Option<T>) -> Option<T> {
    slot.take()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_rule(same_owner, generation, expected, retained_local, requested_local, result)))]
pub fn native_home_matches(
    same_owner: bool,
    generation: u128,
    expected: u128,
    retained_local: bool,
    requested_local: bool,
) -> bool {
    same_owner && generation == expected && retained_local && requested_local
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_directory_rule(directory, observed, expected, result)))]
pub fn native_directory_matches(
    directory: bool,
    observed: (u64, u64),
    expected: (u64, u64),
) -> bool {
    directory && observed.0 == expected.0 && observed.1 == expected.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cache_open_error_rule(raw, invalid, result)))]
pub fn native_cache_open_invalid(raw: Option<i32>, invalid: [i32; 3]) -> bool {
    match raw {
        Some(code) => code == invalid[0] || code == invalid[1] || code == invalid[2],
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures device_url_rule(scheme, host, path, username, password, query, fragment, result)))]
pub fn valid_device_url(
    scheme: &str,
    host: Option<&str>,
    path: &str,
    username: &str,
    password: Option<&str>,
    query: Option<&str>,
    fragment: Option<&str>,
) -> bool {
    scheme == "https"
        && host == Some("auth.openai.com")
        && path == "/codex/device"
        && username.is_empty()
        && password.is_none()
        && query.is_none()
        && fragment.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeDeviceEndpoint<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub path: &'a str,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_device_login_rule(url, code@, parsed_id, result)))]
pub fn admit_native_device_login<T, E>(
    url: NativeDeviceEndpoint<'_>,
    code: &[u8],
    parsed_id: Result<T, E>,
) -> bool {
    valid_device_url(
        url.scheme, url.host, url.path, url.username, url.password, url.query, url.fragment,
    ) && valid_device_code(code) && parsed_id.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_result_bytes_rule(
    shared_owner, access_token, account_capacity, plan_capacity, result
)))]
pub fn subscription_result_bytes(
    shared_owner: usize,
    access_token: usize,
    account_capacity: usize,
    plan_capacity: Option<usize>,
) -> Option<usize> {
    allocation_bytes(
        shared_owner as u128
            + access_token as u128
            + account_capacity as u128
            + plan_capacity.unwrap_or(0) as u128,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_account_type_rule(account, result)))]
pub fn native_account_type(account: Option<&str>) -> bool {
    account == Some("chatgpt")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_claim_rule(record_local, holder_local, result)))]
pub fn admitted_refresh_claim(record_local: bool, holder_local: bool) -> bool {
    record_local && holder_local
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_payload_rule(local, payload, result)))]
pub fn owned_payload<T>(local: bool, payload: T) -> Option<T> {
    if local {
        Some(payload)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_error_rule(adapter_local, error, result)))]
pub fn admitted_error<T>(adapter_local: Option<bool>, error: T) -> Option<T> {
    owned_payload(adapter_local != Some(false), error)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_token_owner_rule(agent_owner, sandbox_owner, agent_sandbox, sandbox, live, result)))]
pub fn runtime_token_owner<'a>(
    agent_owner: &'a str,
    sandbox_owner: &'a str,
    agent_sandbox: &str,
    sandbox: &str,
    live: bool,
) -> Option<&'a str> {
    if runtime_agent_matches(agent_owner, sandbox_owner, agent_sandbox, sandbox, live) {
        Some(agent_owner)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires cache_copy_available(change, copy),
    ensures applied_cache_rule(before, change, copy, result)
))]
pub fn apply_refresh_cache<'a, T, F: FnOnce(&'a T) -> T>(
    before: Option<T>,
    change: CacheUpdate<'a, T>,
    copy: F,
) -> Option<T> {
    match change {
        CacheUpdate::Replace(cache) => Some(copy(cache)),
        CacheUpdate::Clear => None,
        CacheUpdate::Keep => before,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(
    requires refresh_candidate_available(change, new_lease, copy),
    ensures refresh_record_fields_rule(
        *old(cache), change, new_lease, copy, *final(cache), *final(lease)
    ),
))]
pub fn apply_refresh_record_fields<'a, C, L, D, MakeLease, CopyCache>(
    cache: &mut Option<C>,
    lease: &mut Option<L>,
    change: RecordChange<'a, C, D>,
    new_lease: MakeLease,
    copy: CopyCache,
) where
    MakeLease: FnOnce(&'a str, D) -> L,
    CopyCache: FnOnce(&'a C) -> C,
{
    match change {
        RecordChange::Claim {
            holder,
            lease_lifetime,
        } => {
            *lease = Some(new_lease(holder, lease_lifetime));
        }
        RecordChange::Finish(update) => {
            *lease = None;
            let before = cache.take();
            *cache = apply_refresh_cache(before, update, copy);
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeReply<T> {
    ReturnResult(T),
    MissingResult,
    InspectNotification,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_login_notification_rule(method, login_id, success, result)))]
pub fn native_login_notification<'a>(
    method: Option<&str>,
    login_id: Option<&'a str>,
    success: Option<bool>,
) -> Option<(&'a str, bool)> {
    if method != Some("account/login/completed") {
        return None;
    }
    match (login_id, success) {
        (Some(login_id), Some(success)) => Some((login_id, success)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_reply_rule(response_id, request_id, response, result)))]
pub fn native_reply<T>(
    response_id: Option<u64>,
    request_id: u64,
    response: Option<T>,
) -> NativeReply<T> {
    if response_id != Some(request_id) {
        NativeReply::InspectNotification
    } else {
        match response {
            Some(value) => NativeReply::ReturnResult(value),
            None => NativeReply::MissingResult,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_consumption_rule(*old(usable), count, *final(usable), result)))]
pub fn begin_native_frame_consumption(usable: &mut bool, count: usize) -> usize {
    if count != 0 {
        *usable = false;
    }
    count
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_frame_finish_rule(outcome, *final(usable), result)))]
pub fn finish_native_frame_read<T, E>(usable: &mut bool, outcome: Result<T, E>) -> Result<T, E> {
    *usable = outcome.is_ok();
    outcome
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordered_services_rule(expected@, reported@, result)))]
pub fn same_ordered_services(expected: &[&str], reported: &[&str]) -> bool {
    if expected.len() != reported.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.len(),
            expected.len() == reported.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] expected@[i])@ == (#[trigger] reported@[i])@,
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index] != reported[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(expected@[index as int]@ != reported@[index as int]@); }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_metadata_rule(expected@, metadata@, result)))]
pub fn valid_provider_metadata(expected: &[&str], metadata: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= metadata.len(),
            valid_metadata_prefix(expected@, metadata@, index as int),
        decreases metadata.len() - index,
    ))]
    while index < metadata.len() {
        let service = metadata[index];
        if !contains_service(service, expected) {
            return false;
        }
        let earlier = &metadata[..index];
        if contains_service(service, earlier) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(earlier@ =~= metadata@.take(index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(earlier@ =~= metadata@.take(index as int));
            assert(service == metadata@[index as int]);
            assert(valid_metadata_prefix(expected@, metadata@, index as int + 1)) by {
                assert forall |i: int, j: int| 0 <= i < j < index as int + 1 implies
                    (#[trigger] metadata@[i])@ != (#[trigger] metadata@[j])@ by {
                    if j == index {
                        assert(earlier@[i] == metadata@[i]);
                    }
                }
            }
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures all_services_ready_rule(states@, result)))]
pub fn all_services_ready(states: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= states.len(),
            forall |i: int| 0 <= i < index ==> states@[i],
        decreases states.len() - index,
    ))]
    while index < states.len() {
        if !states[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Return the low 64 bits of the next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures wrapped_subscription_revision_rule(revision, result)))]
pub fn wrapped_subscription_revision(revision: u64) -> u64 {
    revision.wrapping_add(1)
}

/// Return the original cache or the caller's missing-cache error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_cached_value_rule(cached, absent, result)))]
pub fn refresh_cached_value<T, E>(cached: Option<T>, absent: E) -> Result<T, E> {
    cached.ok_or(absent)
}

/// Accept the original intent when its UTF-8 length and scalars fit the protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_intent_rule(intent@, result)))]
pub fn subscription_intent(intent: &str) -> bool {
    let bytes = intent.as_bytes();
    if !valid_intent(bytes.len(), false) {
        return false;
    }
    let mut scalars = intent.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= vstd::utf8::encode_utf8(intent@).len() <= 256,
            subscription_intent_prefix(intent@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        // Unicode General Category Cc consists of the C0 and C1 controls.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EXPIRED_LOGIN_TAG: u8 = 2;

/// Refuse writes at or after expiry, except for recording the expiry itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures login_write_expired_rule(now, deadline, state, result)))]
pub fn login_write_expired(now: i128, deadline: i128, state: Option<u8>) -> bool {
    refuses_expired_write(now >= deadline, state == Some(EXPIRED_LOGIN_TAG))
}

/// Compare a prior cache with the current cache before sampling usable lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_cache_changed_rule(original, current, result)))]
pub fn subscription_cache_changed(original: Option<&str>, current: &str) -> bool {
    match original {
        Some(original) => original != current,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_cache_copy_rule(owner, bytes, result)))]
pub fn subscription_cache_copy_bytes(owner: usize, bytes: usize) -> Option<usize> {
    allocation_bytes(owner as u128 + bytes as u128)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires cache_projection_available(change, project),
    ensures cache_projection_rule(change, project, result),
))]
pub fn project_cache_update<'a, T, U: 'a, E, F>(
    change: CacheUpdate<'a, T>,
    project: F,
) -> Result<CacheUpdate<'a, U>, E>
where
    F: FnOnce(&'a T) -> Result<&'a U, E>,
{
    match change {
        CacheUpdate::Replace(cache) => match project(cache) {
            Ok(payload) => Ok(CacheUpdate::Replace(payload)),
            Err(error) => Err(error),
        },
        CacheUpdate::Clear => Ok(CacheUpdate::Clear),
        CacheUpdate::Keep => Ok(CacheUpdate::Keep),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum RefreshSourceFailure<D, S> {
    Domain(D),
    Source(S),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmittedRefreshOutcome<T, D, S> {
    Tokens(T),
    Domain(D),
    Source(S),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preserve_refresh_result_rule(observed, result)))]
pub fn preserve_refresh_result<T, D, S>(
    observed: Option<Result<T, RefreshSourceFailure<D, S>>>,
) -> AdmittedRefreshOutcome<T, D, S> {
    match observed {
        Some(Ok(tokens)) => AdmittedRefreshOutcome::Tokens(tokens),
        Some(Err(RefreshSourceFailure::Domain(error))) => AdmittedRefreshOutcome::Domain(error),
        Some(Err(RefreshSourceFailure::Source(error))) => AdmittedRefreshOutcome::Source(error),
        None => AdmittedRefreshOutcome::TimedOut,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserOwnerPage<C, Q, E> {
    Disabled,
    SignIn,
    Invalid(E),
    Review { caller: C, query: Q },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_owner_page_rule(enabled, caller, query, result)))]
pub fn browser_owner_page<C, A, Q, E>(
    enabled: bool,
    caller: Result<C, A>,
    query: Result<Q, E>,
) -> BrowserOwnerPage<C, Q, E> {
    if !enabled {
        return BrowserOwnerPage::Disabled;
    }
    match (caller, query) {
        (Err(_), _) => BrowserOwnerPage::SignIn,
        (Ok(_), Err(error)) => BrowserOwnerPage::Invalid(error),
        (Ok(caller), Ok(query)) => BrowserOwnerPage::Review { caller, query },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_consent_owner_rule(
    authorization_header, retained, session_owner, subject, use_sandboxes, credential, result
)))]
pub fn retained_consent_owner<'a, T>(
    authorization_header: bool,
    retained: bool,
    session_owner: Option<&str>,
    subject: &str,
    use_sandboxes: bool,
    credential: Option<&'a T>,
) -> Option<&'a T> {
    if authorization_header || !retained || !creation_owner_matches(session_owner, subject) || !use_sandboxes {
        None
    } else {
        credential
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConnectionTargetKind {
    Profile,
    Sandbox,
    Workspace,
    Agent,
    AccessRequest,
    AgentServiceAccess,
    Launch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_target_capability_rule(target, result)))]
pub fn connection_target_capability(target: ConnectionTargetKind) -> TargetCapability {
    match target {
        ConnectionTargetKind::Profile => TargetCapability::CreateSandbox,
        ConnectionTargetKind::AccessRequest | ConnectionTargetKind::AgentServiceAccess => {
            TargetCapability::UseOwnSandboxes
        }
        _ => TargetCapability::AnyConnection,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRED_SANDBOX_TARGET_TAG: u8 = 8;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DELETED_AGENT_TARGET_TAG: u8 = 10;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PUBLIC_PROFILE_TARGET_TAG: u8 = 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionTargetRecord {
    Sandbox(u8),
    Workspace { removed: bool },
    Agent(u8),
    Profile { retired: bool, visibility: u8 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_target_record_rule(record, owner, subject, result)))]
pub fn connection_target_record_visible(
    record: ConnectionTargetRecord,
    owner: &str,
    subject: &str,
) -> bool {
    let (active, public) = match record {
        ConnectionTargetRecord::Sandbox(status) => (status != RETIRED_SANDBOX_TARGET_TAG, false),
        ConnectionTargetRecord::Workspace { removed } => (!removed, false),
        ConnectionTargetRecord::Agent(status) => (status != DELETED_AGENT_TARGET_TAG, false),
        ConnectionTargetRecord::Profile { retired, visibility } => {
            (!retired, visibility == PUBLIC_PROFILE_TARGET_TAG)
        }
    };
    visible_target(owner, subject, active, public)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_policy_read_rule(read, result)))]
pub fn connection_policy_read<T, E>(read: Result<T, E>) -> Option<T> {
    match read {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RepositoryTargetRoute<T> {
    ResolveScope(T),
    ResolveServices,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_target_route_rule(scope, result)))]
pub fn repository_target_route<T>(scope: Option<T>) -> RepositoryTargetRoute<T> {
    match scope {
        Some(scope) => RepositoryTargetRoute::ResolveScope(scope),
        None => RepositoryTargetRoute::ResolveServices,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConnectionCredentialKind {
    Managed,
    ManagedConnection,
    Provided,
    Binding,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_managed_credential_rule(source, result)))]
pub fn connection_credential_is_managed(source: ConnectionCredentialKind) -> bool {
    matches!(source, ConnectionCredentialKind::Managed | ConnectionCredentialKind::ManagedConnection)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_sandbox_scope_rule(
    owner, subject, sandbox, parent, status, source, result
)))]
pub fn connection_sandbox_scope(
    owner: &str,
    subject: &str,
    sandbox: &str,
    parent: &str,
    status: u8,
    source: ConnectionCredentialKind,
) -> bool {
    scope_sandbox_matches(
        owner,
        subject,
        sandbox,
        parent,
        status == RETIRED_SANDBOX_TARGET_TAG,
        connection_credential_is_managed(source),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_repository_selection_rule(initial, selected, result)))]
pub fn initial_repository_selection<'a, T>(
    initial: (&str, &str, &'a T),
    selected: Option<(&str, &str)>,
) -> Option<&'a T> {
    match selected {
        Some((service, connection)) if service == initial.0 && connection == initial.1 => Some(initial.2),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_binding_selection_rule(valid, selected, result)))]
pub fn github_binding_selection<'a, T>(valid: bool, selected: Option<(&str, &'a T)>) -> Option<&'a T> {
    match selected {
        Some((service, selected)) if valid && service == "api-github" => Some(selected),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionError {
    #[cfg_attr(not(verus_keep_ghost), error("Sign in with Codex subscription to continue"))]
    SignInRequired,
    #[cfg_attr(not(verus_keep_ghost), error("Codex subscription sign-in expired; please try again"))]
    Expired,
    #[cfg_attr(not(verus_keep_ghost), error("Codex subscription sign-in was cancelled"))]
    Cancelled,
    #[cfg_attr(not(verus_keep_ghost), error("Codex subscription connection is temporarily unavailable"))]
    Unavailable,
    #[cfg_attr(not(verus_keep_ghost), error("Codex subscription returned an unusable account"))]
    InvalidAccount,
    #[cfg_attr(not(verus_keep_ghost), error("Codex subscription connection changed; please retry"))]
    Changed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_sign_in_required_rule(error, result)))]
pub fn subscription_sign_in_required(error: SubscriptionError) -> bool {
    matches!(error, SubscriptionError::SignInRequired)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_refresh_timeout_rule(observed, result)))]
pub fn subscription_refresh_timeout<T>(observed: Option<Result<T, SubscriptionError>>) -> Result<T, SubscriptionError> {
    match observed {
        Some(result) => result,
        None => Err(SubscriptionError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures previous_subscription_account_rule(expected, observed, result)))]
pub fn previous_subscription_account_matches(expected: Option<&str>, observed: &str) -> bool {
    match expected {
        Some(account) => account_matches(account, observed),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_domain_error_rule(observed, result)))]
pub fn refresh_domain_error<'a, D, S>(observed: &'a RefreshSourceFailure<D, S>) -> Option<&'a D> {
    match observed {
        RefreshSourceFailure::Domain(error) => Some(error),
        RefreshSourceFailure::Source(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeHomePlan<T> {
    pub directory_mode: u32,
    pub seed: Option<(T, u32)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_plan_rule(cache, result)))]
pub fn native_home_plan<T>(cache: Option<T>) -> NativeHomePlan<T> {
    NativeHomePlan {
        directory_mode: 0o700,
        seed: match cache {
            Some(cache) => Some((cache, 0o600)),
            None => None,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeSpawn<C, E> {
    pub child: Result<C, E>,
    pub remove_home: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_spawn_result_rule(observed, result)))]
pub fn native_spawn_result<C, E>(observed: Result<C, E>) -> NativeSpawn<C, E> {
    let remove_home = observed.is_err();
    NativeSpawn { child: observed, remove_home }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_cleanup_rule(runtime, home, result)))]
pub fn native_cleanup<R, E, H>(runtime: Result<R, E>, home: Option<H>) -> Option<(R, Option<H>)> {
    match runtime {
        Ok(runtime) => Some((runtime, home)),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_login_failure_rule(error, result)))]
pub fn native_login_failure(error: SubscriptionError) -> LoginFailure {
    match error {
        SubscriptionError::Expired => LoginFailure::Expired,
        SubscriptionError::Cancelled => LoginFailure::Cancelled,
        _ => LoginFailure::Failed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeRequestWire<'a> {
    Initialize {
        id: u64,
        method: &'static str,
        client_name: &'static str,
        version: &'a str,
        experimental_api: bool,
    },
    Initialized {
        method: &'static str,
    },
    ReadAccount {
        id: u64,
        method: &'static str,
        refresh_token: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_request_wire_rule(request, version, result)))]
pub fn native_request_wire(request: NativeRefreshRequest, version: &str) -> NativeRequestWire<'_> {
    match request {
        NativeRefreshRequest::Initialize { id } => NativeRequestWire::Initialize {
            id,
            method: "initialize",
            client_name: "cma_subscription_connection",
            version,
            experimental_api: false,
        },
        NativeRefreshRequest::Initialized => NativeRequestWire::Initialized {
            method: "initialized",
        },
        NativeRefreshRequest::ReadAccount { id } => NativeRequestWire::ReadAccount {
            id,
            method: "account/read",
            refresh_token: true,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_request_suffix_rule(serialized, result)))]
pub fn native_request_suffix<E>(serialized: Result<(), E>) -> Result<u8, E> {
    match serialized {
        Ok(()) => Ok(b'\n'),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_opened_cache_rule(regular, result)))]
pub fn native_opened_cache(regular: Option<bool>) -> Result<(), SubscriptionError> {
    if regular == Some(true) {
        Ok(())
    } else {
        Err(SubscriptionError::InvalidAccount)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeCacheReadStep {
    Finish,
    Advance(usize),
    Retry,
    Refuse(SubscriptionError),
}

/// Classify one read and retain the exact cursor. The overflow callback retains
/// ordinary Rust addition behavior if a reader reports an impossible count.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires native_cache_read_overflow_available(used, observed, overflow),
    ensures native_cache_read_step_rule(used, observed, overflow, result),
))]
pub fn native_cache_read_step<F: FnOnce(usize, usize) -> usize>(
    used: usize,
    observed: Result<usize, bool>,
    overflow: F,
) -> NativeCacheReadStep {
    match observed {
        Ok(0) => NativeCacheReadStep::Finish,
        Ok(count) => NativeCacheReadStep::Advance(match used.checked_add(count) {
            Some(next) => next,
            None => overflow(used, count),
        }),
        Err(true) => NativeCacheReadStep::Retry,
        Err(false) => NativeCacheReadStep::Refuse(SubscriptionError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_utf8_result_rule(observed, result)))]
pub fn native_utf8_result<T, E>(observed: Result<T, E>) -> Result<T, (E, SubscriptionError)> {
    match observed {
        Ok(text) => Ok(text),
        Err(bytes) => Err((bytes, SubscriptionError::Unavailable)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionCacheDecodeFailure<E> {
    Refused(E),
    Account(SubscriptionError),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_cache_error_rule(observed, result)))]
pub fn refresh_cache_error<E>(
    observed: SubscriptionCacheDecodeFailure<E>,
) -> RefreshSourceFailure<SubscriptionError, E> {
    match observed {
        SubscriptionCacheDecodeFailure::Account(error) => RefreshSourceFailure::Domain(error),
        SubscriptionCacheDecodeFailure::Refused(error) => RefreshSourceFailure::Source(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InitialSubscriptionRead<T> {
    Existing(T),
    Insert,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_subscription_read_rule(observed, result)))]
pub fn initial_subscription_read<T, E>(
    observed: Result<Option<T>, E>,
) -> Result<InitialSubscriptionRead<T>, E> {
    match observed {
        Ok(Some(record)) => Ok(InitialSubscriptionRead::Existing(record)),
        Ok(None) => Ok(InitialSubscriptionRead::Insert),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_problem_detail_rule(default, guidance, result)))]
pub fn browser_problem_detail<'a>(default: &'a str, guidance: Option<&'a str>) -> &'a str {
    guidance.unwrap_or(default)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserSubscriptionDecision {
    Start,
    Reconnect,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_subscription_decision_rule(service, force, result)))]
pub fn browser_subscription_decision(service: &str, force: bool) -> Option<BrowserSubscriptionDecision> {
    if service != "cma:codex-subscription" {
        None
    } else if force {
        Some(BrowserSubscriptionDecision::Reconnect)
    } else {
        Some(BrowserSubscriptionDecision::Start)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_form_content_type_rule(content, result)))]
pub fn browser_form_content_type(content: Option<&[u8]>) -> bool {
    let Some(header) = content else {
        return false;
    };
    // Registered form media type in the WHATWG URL Standard, section 5.
    let prefix = [
        b'a', b'p', b'p', b'l', b'i', b'c', b'a', b't', b'i', b'o', b'n', b'/',
        b'x', b'-', b'w', b'w', b'w', b'-', b'f', b'o', b'r', b'm', b'-',
        b'u', b'r', b'l', b'e', b'n', b'c', b'o', b'd', b'e', b'd',
    ];
    if header.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            content == Some(header),
            i <= prefix.len(),
            prefix@ =~= browser_form_media_type(),
            header.len() >= prefix.len(),
            forall |at: int| 0 <= at < i ==> header@[at] == prefix@[at],
        decreases prefix.len() - i,
    ))]
    while i < prefix.len() {
        if header[i] != prefix[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(header@[i as int] != browser_form_media_type()[i as int]);
                assert(browser_form_content_type_rule(content, false));
            }
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeSubscriptionReadRefusal<E> {
    Missing,
    Source(E),
}

/// Keep the original record or distinguish absence from a failed lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures runtime_subscription_read_rule(observed, result),
))]
pub fn runtime_subscription_read<T, E>(
    observed: Result<Option<T>, E>,
) -> Result<T, RuntimeSubscriptionReadRefusal<E>> {
    match observed {
        Ok(Some(record)) => Ok(record),
        Ok(None) => Err(RuntimeSubscriptionReadRefusal::Missing),
        Err(error) => Err(RuntimeSubscriptionReadRefusal::Source(error)),
    }
}

/// Select the original requirement only when both current selectors match.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures optional_initial_repository_selection_rule(initial, selected, result),
))]
pub fn optional_initial_repository_selection<'a, T>(
    initial: Option<(&str, &str, &'a T)>,
    selected: Option<(&str, &str)>,
) -> Option<&'a T> {
    match initial {
        Some(requirement) => initial_repository_selection(requirement, selected),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessRequestReadError {
    AccountDeletionInProgress,
    NotFound,
    Forbidden,
    OwnerAuthorityRequired,
    ServiceConnectionRequired,
    Invalid,
    Conflict,
    StaleGithubApproval,
    CatalogUnlisted,
    CatalogChanged,
    CatalogSlugCollision,
    CatalogUnavailable,
    Unavailable,
}

/// Carry the approved observations or return the browser's corresponding refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures access_request_read_rule(observed, result)))]
pub fn access_request_read<T>(
    observed: Result<T, AccessRequestReadError>,
) -> Result<T, ConnectionError> {
    match observed {
        Ok(services) => Ok(services),
        Err(AccessRequestReadError::NotFound) => Err(ConnectionError::NotFound),
        Err(AccessRequestReadError::Conflict) => Err(ConnectionError::Changed),
        Err(AccessRequestReadError::Forbidden) => Err(ConnectionError::Forbidden),
        Err(_) => Err(ConnectionError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceReadError {
    Missing,
    InvalidCreation,
    Unavailable,
}

/// Keep the complete checked observation and preserve the distinctions in the public refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provenance_read_rule(observed, result)))]
pub fn provenance_read<T>(observed: Result<T, ProvenanceReadError>) -> Result<T, ConnectionError> {
    match observed {
        Ok(provenance) => Ok(provenance),
        Err(ProvenanceReadError::Missing | ProvenanceReadError::InvalidCreation) => {
            Err(ConnectionError::NotFound)
        }
        Err(ProvenanceReadError::Unavailable) => Err(ConnectionError::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVE_SANDBOX_TARGET_TAG: u8 = 1;

/// Read-only Sandbox and credential observations for the repository report.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RepositoryBindingObservations {
    pub runtime_generation: Option<u64>,
    pub scope_runtime_matches: Option<bool>,
    pub operation_in_flight: bool,
    pub sandbox_valid: bool,
    pub credential_valid: bool,
    pub delivered: bool,
    pub pending: bool,
    pub current_generation: Option<u64>,
    pub generation_floor: u64,
    pub key_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingCandidate<'a> {
    pub service: &'a str,
    pub connection: &'a str,
    pub in_scope: bool,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_repository_binding_rule(observed, agent_generation, sandbox_status, source, selection, result)))]
pub fn observed_repository_binding<'a>(
    observed: &RepositoryBindingObservations,
    agent_generation: Option<u64>,
    sandbox_status: u8,
    source: ConnectionCredentialKind,
    selection: Option<BindingCandidate<'a>>,
) -> BindingProgress<'a> {
    let runtime_matches = binding_runtime_matches(
        observed.runtime_generation,
        agent_generation,
        observed.scope_runtime_matches,
    );
    let eligible_sandbox =
        runtime_matches && !observed.operation_in_flight && observed.sandbox_valid;
    let active = eligible_sandbox && sandbox_status == ACTIVE_SANDBOX_TARGET_TAG;
    let rotation_needed = observed.generation_floor > 0
        && match observed.current_generation {
            Some(generation) => generation <= observed.generation_floor,
            None => true,
        };
    let managed = connection_credential_is_managed(source);
    let candidate = match &selection {
        Some(chosen) => Some((chosen.service, chosen)),
        None => None,
    };
    let selected = match github_binding_selection(
        eligible_sandbox && managed && observed.credential_valid,
        candidate,
    ) {
        Some(chosen) => {
            let confirmed_generation = match observed.current_generation {
                Some(generation)
                    if delivered_generation(
                        active,
                        observed.delivered,
                        observed.pending,
                        generation,
                        observed.generation_floor,
                        observed.key_generation,
                    ) =>
                {
                    Some(generation)
                }
                _ => None,
            };
            Some(BindingSelection {
                connection: chosen.connection,
                in_scope: chosen.in_scope,
                confirmed_generation,
                revision: chosen.revision,
                rotation_scheduled: active && (rotation_needed || observed.pending),
            })
        }
        None => None,
    };
    repository_binding(
        BindingSandbox {
            runtime_matches,
            operation_in_flight: observed.operation_in_flight,
            valid: observed.sandbox_valid,
        },
        managed,
        observed.credential_valid,
        selected,
    )
}
