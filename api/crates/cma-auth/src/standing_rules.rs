//! Account erasure route classification and session entitlement reporting.

use crate::request_audit::Credential;
use cma_types::{
    resource_access::CredentialSource, ActivityChannel, Authorization, Caller, Capability, SubjectId,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("standing_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StandingGate {
    RequiresOwnerSession,
    Allow,
    Read,
    Write,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OpeningStandingCheck {
    CachedDenial,
    OpeningRead,
    AccountGate,
}

// Rule — Personal inventory deferral takes priority. Otherwise reuse the opening check on the exact supported method and matched route.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures opening_standing_check_rule(defer_inventory, personal_inventory, method, route, plan)))]
pub fn opening_standing_check(
    defer_inventory: bool,
    personal_inventory: bool,
    method: &str,
    route: Option<&str>,
) -> OpeningStandingCheck {
    if defer_inventory && personal_inventory {
        return OpeningStandingCheck::CachedDenial;
    }
    let Some(path) = route else {
        return OpeningStandingCheck::AccountGate;
    };
    if is_agent_command_admission_route(method, route)
        || (method == "GET"
            && (path == "/api/v1/sandboxes"
                || path == "/api/v1/sandboxes/{id}"
                || path == "/api/v1/workspaces/{id}"
                || path == "/api/v1/agents"
                || path == "/api/v1/agents/{id}/transcript"
                || path == "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
                || path == "/api/v2/responses/{response_id}"
                || path == "/api/v2/responses/{response_id}/events"
                || path == "/api/v2/responses/{response_id}/output"
                || path == "/api/v2/agents/{agent_id}/queued-inputs"
                || path == "/api/v1/agui/events"))
    {
        OpeningStandingCheck::OpeningRead
    } else {
        OpeningStandingCheck::AccountGate
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StandingVerdict {
    Allow,
    Erasing,
    Unavailable,
}

// Rule — An observed live account is sufficient, erasure refuses the request, and a failed read is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures account_standing_verdict_rule(erasing, verdict)))]
pub fn account_standing_verdict(erasing: Option<bool>) -> StandingVerdict {
    match erasing {
        Some(false) => StandingVerdict::Allow,
        Some(true) => StandingVerdict::Erasing,
        None => StandingVerdict::Unavailable,
    }
}

// Rule — An opening read authorizes only the returned evidence, refuses erasure on its absence, and preserves unavailability.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures opening_standing_verdict_rule(read, verdict)))]
pub fn opening_standing_verdict<T, E>(read: &Result<Option<T>, E>) -> StandingVerdict {
    match read {
        Ok(Some(_)) => StandingVerdict::Allow,
        Ok(None) => StandingVerdict::Erasing,
        Err(_) => StandingVerdict::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PostAuthReadRefusal<E> {
    Standing(E),
    AuditUnavailable,
}

// Rule — Refuse on the exact standing error first, then on audit failure, otherwise keep the original standing and custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures post_auth_read_rule(standing, audit, custody, result),
))]
pub fn complete_post_auth_read<S, C, R, A>(
    standing: Result<S, R>,
    audit: Result<(), A>,
    custody: C,
) -> Result<(S, C), PostAuthReadRefusal<R>> {
    let standing = match standing {
        Ok(standing) => standing,
        Err(error) => return Err(PostAuthReadRefusal::Standing(error)),
    };
    if audit.is_err() {
        return Err(PostAuthReadRefusal::AuditUnavailable);
    }
    Ok((standing, custody))
}

// Rule — Forward the exact bytes of a single valid operation key for the public creation-key check.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures sole_post_auth_key_rule(first, multiple, key)))]
pub fn sole_post_auth_key(first: Option<&[u8]>, multiple: bool) -> Option<&[u8]> {
    let key = first?;
    if multiple || !cma_types::operation::valid_idempotency_key(key) {
        return None;
    }
    Some(key)
}

// Rule — These status and sign-out paths stay available during account erasure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == erasure_exception(method, path)))]
pub fn allowed_while_erasing(method: &str, path: &str) -> bool {
    (method == "GET" && (path == "/auth/session" || path == "/api/v1/account/deletion"))
        || ((method == "GET" || method == "POST") && path == "/auth/logout")
}

// Rule — Require the owner for deletion routes before considering erasure exceptions and standing reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standing_gate_rule(method, path, owner, result)))]
pub fn standing_gate(method: &str, path: &str, owner: bool) -> StandingGate {
    if path == "/api/v1/account/deletion" && (method == "GET" || method == "POST") && !owner {
        return StandingGate::RequiresOwnerSession;
    }
    if allowed_while_erasing(method, path)
        || (method == "POST" && path == "/api/v1/account/deletion" && owner)
    {
        return StandingGate::Allow;
    }
    if method == "GET" || method == "HEAD" {
        StandingGate::Read
    } else {
        StandingGate::Write
    }
}

// Rule — Report the account-deletion entitlement only for the same verified owner when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_entitlement_rule(caller, authority, enabled, result)))]
pub fn includes_delete_own_account(
    caller: &SubjectId,
    authority: Option<&SubjectId>,
    enabled: bool,
) -> bool {
    enabled
        && match authority {
            Some(owner) => caller.as_str() == owner.as_str(),
            None => false,
        }
}

// Rule — Every capability carries its published session entitlement name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures entitlement_name(capability, result)))]
pub fn wire_name(capability: Capability) -> &'static str {
    match capability {
        Capability::CreateSandbox => "create_sandbox",
        Capability::UseOwnSandboxes => "use_own_sandboxes",
        Capability::DeleteOwnSandbox => "delete_own_sandbox",
        Capability::ManageOwnBots => "manage_own_bots",
        Capability::ManageOwnProfiles => "manage_own_profiles",
        Capability::PublishTriggers => "publish_triggers",
        Capability::LaunchTriggers => "launch_triggers",
        Capability::ReadAllSandboxes => "read_all_sandboxes",
        Capability::ControlAnySandbox => "control_any_sandbox",
        Capability::ReadRuntimeInventory => "read_runtime_inventory",
        Capability::ReadEventLog => "read_event_log",
        Capability::ReadActivityLog => "read_activity_log",
        Capability::ReadUserDirectory => "read_user_directory",
        Capability::ConfigurePlatform => "configure_platform",
        Capability::UseBindingConversations => "use_binding_conversations",
        Capability::ManageProviderBindings => "manage_provider_bindings",
        Capability::ManageGatewayRecords => "manage_gateway_records",
    }
}

// Rule — Responses command admission applies only to POST on a supported matched route template.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_command_route(method, matched)))]
pub fn is_response_command_route(method: &str, matched: Option<&str>) -> bool {
    let Some(path) = matched else { return false };
    method == "POST"
        && (path == "/api/v2/responses"
            || path == "/api/v2/agents/{agent_id}/responses"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/controls"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/interrupt"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/queued-input"
            || path == "/api/v2/agents/{agent_id}/responses/{response_id}/send-now")
}

// Rule — Direct Agent commands apply only to POST on one of the matched input or control templates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agent_command_route(method, matched)))]
pub fn is_agent_command_admission_route(method: &str, matched: Option<&str>) -> bool {
    let Some(path) = matched else { return false };
    method == "POST"
        && (path == "/api/v1/agents/{id}/input"
            || path == "/api/v1/agents/{id}/steer"
            || path == "/api/v1/agents/{id}/interrupt"
            || path == "/api/v1/agents/{id}/approvals/{request_id}")
}

// Rule — Defer the opening standing read only for an enabled, keyed, unbound own-Sandbox deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_deferral_rule(enabled, method, route, unbound, authorized, key, result)))]
pub fn defer_sandbox_delete(
    enabled: bool,
    method: &str,
    route: Option<&str>,
    unbound: bool,
    authorized: bool,
    key: bool,
) -> bool {
    enabled
        && method == "DELETE"
        && match route {
            Some(path) => path == "/api/v1/sandboxes/{id}",
            None => false,
        }
        && unbound
        && authorized
        && key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DirectCommandDeferral<'a> {
    pub enabled: bool,
    pub method: &'a str,
    pub route: Option<&'a str>,
    pub unbound: bool,
    pub can_use_sandboxes: bool,
    pub independent: bool,
}

impl DirectCommandDeferral<'_> {
    // Rule — Check the prerequisites before inspecting the delegated command credential.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == may_check_direct_command(self)))]
    pub fn eligible(&self) -> bool {
        self.enabled
            && is_agent_command_admission_route(self.method, self.route)
            && self.unbound
            && self.can_use_sandboxes
            && self.independent
    }

    // Rule — Eligible Agent commands also require a usable command credential and a valid idempotency key.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_command_deferral_rule(self, command_authority, key, result)))]
    pub fn complete(&self, command_authority: bool, key: bool) -> bool {
        self.eligible() && command_authority && key
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostAuthReadSchedule {
    DirectCommand,
    ResponseSubmission,
    AgentCommand,
    SandboxDeletion,
    Concurrent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalInventoryRoute {
    Agents,
    Sandboxes,
}

// Rule — Inspect personal inventory only for GET on the exact Agent or Sandbox collection path.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures personal_inventory_route_rule(method, path, route),
))]
pub fn personal_inventory_route(method: &str, path: &str) -> Option<PersonalInventoryRoute> {
    if method != "GET" {
        return None;
    }
    if path == "/api/v1/agents" {
        Some(PersonalInventoryRoute::Agents)
    } else if path == "/api/v1/sandboxes" {
        Some(PersonalInventoryRoute::Sandboxes)
    } else {
        None
    }
}

// Rule — Exclude organization queries from personal inventory and require the exact false value for Sandbox sharing.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures personal_inventory_query_rule(route, key, value, allowed),
))]
pub fn personal_inventory_query_allows(route: PersonalInventoryRoute, key: &str, value: &str) -> bool {
    key != "organization"
        && (!matches!(route, PersonalInventoryRoute::Sandboxes)
            || key != "shared"
            || value == "false")
}

// Rule — Select the exact post-auth standing and custody schedule for the matched request.
#[cfg_attr(verus_keep_ghost, verus_spec(schedule =>
    ensures post_auth_schedule_rule(command, can_delete, command_authority, key, schedule),
))]
pub fn post_auth_read_schedule(
    command: &DirectCommandDeferral<'_>,
    can_delete: bool,
    command_authority: bool,
    key: bool,
) -> PostAuthReadSchedule {
    if command.complete(command_authority, key) {
        PostAuthReadSchedule::DirectCommand
    } else if command.unbound && is_response_command_route(command.method, command.route) {
        PostAuthReadSchedule::ResponseSubmission
    } else if command.unbound && is_agent_command_admission_route(command.method, command.route) {
        PostAuthReadSchedule::AgentCommand
    } else if defer_sandbox_delete(
        command.enabled,
        command.method,
        command.route,
        command.unbound,
        can_delete,
        key,
    ) {
        PostAuthReadSchedule::SandboxDeletion
    } else {
        PostAuthReadSchedule::Concurrent
    }
}

// Rule — Only the exact GET Sandbox collection template may defer the personal inventory read.
#[cfg_attr(verus_keep_ghost, verus_spec(eligible =>
    ensures post_auth_inventory_template_rule(method, template, eligible),
))]
pub fn post_auth_inventory_template(method: &str, template: Option<&str>) -> bool {
    method == "GET" && matches!(template, Some(path) if path == "/api/v1/sandboxes")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredPostAuthAction<T> {
    ReturnEvidence(Option<T>),
    CheckStanding,
    ResolveOpening(T),
}

// Rule — An audit failure requires the standing check for that deferred schedule before refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures deferred_post_auth_rule(opening, audit, action),
))]
pub fn deferred_post_auth_action<T, E>(
    opening: Option<T>,
    audit: Result<(), E>,
) -> DeferredPostAuthAction<T> {
    match (opening, audit) {
        (task, Ok(())) => DeferredPostAuthAction::ReturnEvidence(task),
        (Some(task), Err(_)) => DeferredPostAuthAction::ResolveOpening(task),
        (None, Err(_)) => DeferredPostAuthAction::CheckStanding,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostAuthAuditRoute {
    Inactive,
    Proxy,
    Browser,
    Binding,
    Independent,
    Other,
}

// Rule — Audit only a scoped attempt and give the verified proxy precedence over other provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures post_auth_audit_route_rule(active, verified_proxy, provider, source, route),
))]
pub fn post_auth_audit_route<T>(
    active: bool,
    verified_proxy: bool,
    provider: bool,
    source: &CredentialSource<T>,
) -> PostAuthAuditRoute {
    if !active {
        return PostAuthAuditRoute::Inactive;
    }
    if verified_proxy {
        return PostAuthAuditRoute::Proxy;
    }
    match source {
        CredentialSource::Retained if provider => PostAuthAuditRoute::Browser,
        CredentialSource::Binding => PostAuthAuditRoute::Binding,
        CredentialSource::Independent { .. } => PostAuthAuditRoute::Independent,
        _ => PostAuthAuditRoute::Other,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PostAuthAttribution {
    pub channel: ActivityChannel,
    pub credential: Credential,
    pub scope: &'static str,
}

// Rule — Preserve the audit channel, credential and scope for the exact provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(attribution =>
    ensures post_auth_audit_attribution_rule(route, bearer, attribution),
))]
pub fn post_auth_audit_attribution(
    route: PostAuthAuditRoute,
    bearer: Option<&str>,
) -> Option<PostAuthAttribution> {
    let (channel, credential, scope) = match route {
        PostAuthAuditRoute::Inactive => return None,
        PostAuthAuditRoute::Proxy => (ActivityChannel::Api, Credential::IdentityProxy, "proxy"),
        PostAuthAuditRoute::Browser => (ActivityChannel::Web, Credential::WebSession, "personal"),
        PostAuthAuditRoute::Binding => (ActivityChannel::Service, Credential::BindingKey, "binding"),
        PostAuthAuditRoute::Independent => {
            let credential = match bearer {
                Some(token) if crate::rules::is_agent_key(token) => Credential::AgentKey,
                _ => Credential::DirectBearer,
            };
            (ActivityChannel::Api, credential, "personal")
        }
        PostAuthAuditRoute::Other => (ActivityChannel::Unknown, Credential::Other, "unspecified"),
    };
    Some(PostAuthAttribution {
        channel,
        credential,
        scope,
    })
}

// Rule — The account-deletion resource gets the private no-store header for its exact GET and POST requests.
#[cfg_attr(verus_keep_ghost, verus_spec(header =>
    ensures account_deletion_cache_header_rule(method, path, header),
))]
pub fn account_deletion_cache_header(method: &str, path: &str) -> Option<&'static str> {
    if path == "/api/v1/account/deletion" && (method == "GET" || method == "POST") {
        Some("private, no-store")
    } else {
        None
    }
}

// RFC 9110 §15.6.4 defines Service Unavailable (503).
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PEER_SERVICE_UNAVAILABLE: u16 = 503;

// Rule — Map only a peer-resolution Service Unavailable status to the store failure response.
#[cfg_attr(verus_keep_ghost, verus_spec(store_failure =>
    ensures peer_preview_refusal_rule(status, store_failure),
))]
pub fn peer_preview_uses_store_failure(status: u16) -> bool {
    status == PEER_SERVICE_UNAVAILABLE
}

// Rule — Release the original preview only when it completed in time and the receipt is still live.
#[cfg_attr(verus_keep_ghost, verus_spec(released =>
    ensures peer_preview_release_rule(observed, released),
))]
pub fn peer_preview_release<T>(observed: Option<(T, bool)>) -> Option<T> {
    match observed {
        Some((response, true)) => Some(response),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayEntry<'a, P> {
    Refuse,
    RecheckPeer(&'a P),
    RequestBound,
    RetainedProvider,
    ResolveFresh,
}

// Rule — Recheck peer custody first, preserve a bound read, or select the original retained or fresh path.
#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures relay_entry_rule(source, peer, browser, provider, entry),
))]
pub fn relay_entry<'a, Time, P>(
    source: &CredentialSource<Time>,
    peer: Option<&'a P>,
    browser: bool,
    provider: bool,
) -> RelayEntry<'a, P> {
    if let Some(peer) = peer {
        if browser {
            return RelayEntry::Refuse;
        }
        return RelayEntry::RecheckPeer(peer);
    }
    match source {
        CredentialSource::RequestBoundRead { .. } if browser => RelayEntry::Refuse,
        CredentialSource::RequestBoundRead { .. } => RelayEntry::RequestBound,
        CredentialSource::Retained if provider => RelayEntry::RetainedProvider,
        _ => RelayEntry::ResolveFresh,
    }
}

// Rule — Relay authority must carry the exact requested subject and complete ordered capability set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_authority_rule(current, requested, observed, expected@, accepted),
))]
pub fn relay_authority_matches(
    current: &str,
    requested: &str,
    observed: Option<&[Capability]>,
    expected: &[Capability],
) -> bool {
    if current != requested {
        return false;
    }
    let Some(observed_grants) = observed else {
        return false;
    };
    if observed_grants.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            observed == Some(observed_grants),
            current@ =~= requested@,
            index <= expected.len(),
            expected.len() == observed_grants.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] expected@[i] == observed_grants@[i],
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index] != observed_grants[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(expected@[index as int] != observed_grants@[index as int]);
                assert(exists|i: int| 0 <= i < expected@.len()
                    && #[trigger] expected@[i] != observed_grants@[i]);
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A peer receipt carries only the original retained subject and complete capability set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures relay_peer_authority_rule(source, current, requested, published@, expected@, accepted),
))]
pub fn relay_peer_authority_matches<Time>(
    source: &CredentialSource<Time>,
    current: &str,
    requested: &str,
    published: &[Capability],
    expected: &[Capability],
) -> bool {
    matches!(source, CredentialSource::Retained)
        && relay_authority_matches(current, requested, Some(published), expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayRead<T, E> {
    Current(T),
    Missing,
    Unavailable(E),
}

// Rule — A relay store read preserves a present record, distinguishes absence, and returns its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures relay_read_rule(observed, read),
))]
pub fn relay_read<T, E>(observed: Result<Option<T>, E>) -> RelayRead<T, E> {
    match observed {
        Ok(Some(value)) => RelayRead::Current(value),
        Ok(None) => RelayRead::Missing,
        Err(error) => RelayRead::Unavailable(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayRecheck<'a, P, B, V> {
    Peer(&'a P),
    Local {
        browser: Option<&'a B>,
        verification: Option<&'a V>,
    },
}

// Rule — Recheck the original peer first, otherwise keep the browser custody and local evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures relay_recheck_plan_rule(peer, browser, verification, plan),
))]
pub fn relay_recheck_plan<'a, P, B, V>(
    peer: Option<&'a P>,
    browser: Option<&'a B>,
    verification: Option<&'a V>,
) -> RelayRecheck<'a, P, B, V> {
    match peer {
        Some(receipt) => RelayRecheck::Peer(receipt),
        None => RelayRecheck::Local {
            browser,
            verification,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayCustodyFailure {
    Changed,
    PublicationChanged,
    ConsumptionChanged,
    StoreUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayCustodyRefusal {
    Unauthorized,
    Unavailable,
}

// Rule — Only a confirmed custody change is unauthorized; other recheck failures are unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures relay_custody_refusal_rule(failure, refusal),
))]
pub fn relay_custody_refusal(failure: RelayCustodyFailure) -> RelayCustodyRefusal {
    match failure {
        RelayCustodyFailure::Changed => RelayCustodyRefusal::Unauthorized,
        RelayCustodyFailure::PublicationChanged
        | RelayCustodyFailure::ConsumptionChanged
        | RelayCustodyFailure::StoreUnavailable => RelayCustodyRefusal::Unavailable,
    }
}

// Rule — Only retained authority with a credential and exactly one receipt may keep that receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures retained_request_receipt_rule(source, credential, receipts@, selected),
))]
pub fn retained_request_receipt<'a, Time, Receipt>(
    source: &CredentialSource<Time>,
    credential: Option<&str>,
    receipts: &'a [Receipt],
) -> Option<&'a Receipt> {
    if matches!(source, CredentialSource::Retained) && credential.is_some() && receipts.len() == 1 {
        Some(&receipts[0])
    } else {
        None
    }
}

// Rule — Keep a request evidence envelope only when it owns evidence or a pending standing check.
#[cfg_attr(verus_keep_ghost, verus_spec(needed =>
    ensures request_evidence_needed_rule(browser, bearer, retained, opening, deferred, needed),
))]
pub fn request_evidence_needed<B, K, R, O, D>(
    browser: Option<&B>,
    bearer: Option<&K>,
    retained: Option<&R>,
    opening: Option<&O>,
    deferred: Option<&D>,
) -> bool {
    browser.is_some()
        || bearer.is_some()
        || retained.is_some()
        || opening.is_some()
        || deferred.is_some()
}

// Rule — Only the same subject and incarnation may retry with a strictly newer credential generation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures browser_successor_rule(previous_subject, subject, previous_incarnation, incarnation,
        previous_generation, generation, allowed),
))]
pub fn browser_successor_allowed(
    previous_subject: &str,
    subject: &str,
    previous_incarnation: &str,
    incarnation: &str,
    previous_generation: u64,
    generation: u64,
) -> bool {
    subject == previous_subject
        && incarnation == previous_incarnation
        && generation > previous_generation
}

// Rule — A usable browser credential has a nonblank access token and a strictly future expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(usable =>
    ensures browser_usable_token_rule(token, remaining, usable),
))]
pub fn browser_token_is_usable(token: &str, remaining: Option<u128>) -> bool {
    matches!(remaining, Some(nanos) if nanos > 0) && cma_types::nonblank(token)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserLoginStart {
    ReadSubject,
    Refuse,
    DeleteExpiredLogin,
}

// Rule — Resolve only a live browser login. Clean up an expired login only in a writable request.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures browser_login_start_rule(remaining, read_only, action),
))]
pub fn browser_login_start(remaining: Option<u128>, read_only: bool) -> BrowserLoginStart {
    if matches!(remaining, Some(nanos) if nanos > 0) {
        BrowserLoginStart::ReadSubject
    } else if read_only {
        BrowserLoginStart::Refuse
    } else {
        BrowserLoginStart::DeleteExpiredLogin
    }
}

// Rule — Select the observed expiry only for the original browser subject, incarnation, generation and access token.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures browser_custody_token_rule(original, observed, token, observed_token, selected),
))]
pub fn browser_custody_token<Expiry>(
    original: (&str, &str, u64),
    observed: (&str, &str, u64),
    token: &str,
    observed_token: Option<(&str, Expiry)>,
) -> Option<Expiry> {
    if original.0 != observed.0 || original.1 != observed.1 || original.2 != observed.2 {
        return None;
    }
    match observed_token {
        Some((current, expiry)) if current == token => Some(expiry),
        _ => None,
    }
}

// Rule — The observed expiry must be strictly future and, for exact custody, equal the original expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures browser_custody_expiry_rule(original, observed, exact, accepted),
))]
pub fn browser_custody_expiry(original: Option<u128>, observed: Option<u128>, exact: bool) -> bool {
    matches!(observed, Some(nanos) if nanos > 0) && (!exact || original == observed)
}

// Rule — Terminal custody validation needs the joined read whenever the proposal is absent or has a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(joined =>
    ensures browser_final_read_rule(proposal, receipt, joined),
))]
pub fn browser_final_read<Proposal, Receipt>(
    proposal: Option<&Proposal>,
    receipt: Option<&Receipt>,
) -> bool {
    proposal.is_none() || receipt.is_some()
}

// Rule — Emit a new browser relay proof only when the original request exposes a credential and supplied a slot.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures browser_relay_slot_rule(slot, credential, selected),
))]
pub fn browser_relay_slot<Slot>(
    slot: Option<Slot>,
    credential: Option<&str>,
) -> Option<Slot> {
    if credential.is_some() {
        slot
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BrowserRetryCause {
    Rotation,
    Publication,
    Consumption,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserRetryPath {
    RefuseUnchangedConsumption,
    Publication { unchanged: bool },
    Successor,
}

// Rule — Only an unchanged credential after consumption failure is refused before trying a new credential.
#[cfg_attr(verus_keep_ghost, verus_spec(path =>
    ensures browser_retry_path_rule(cause, custody, path),
))]
pub fn browser_retry_path<Error>(
    cause: BrowserRetryCause,
    custody: Option<Result<(), Error>>,
) -> BrowserRetryPath {
    let unchanged = matches!(custody, Some(Ok(())));
    match cause {
        BrowserRetryCause::Consumption if unchanged => BrowserRetryPath::RefuseUnchangedConsumption,
        BrowserRetryCause::Publication => BrowserRetryPath::Publication { unchanged },
        BrowserRetryCause::Consumption | BrowserRetryCause::Rotation => BrowserRetryPath::Successor,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserRetryCompletion<Output, Error> {
    Recovered(Output),
    StoreError(Error),
    RequireSignIn,
}

// Rule — Recover only a completed retry inside the original deadline, and retain store errors.
#[cfg_attr(verus_keep_ghost, verus_spec(completion =>
    ensures browser_retry_completion_rule(result, remaining, completion),
))]
pub fn browser_retry_completion<Output, Error>(
    result: Result<Option<Output>, Error>,
    remaining: Option<u128>,
) -> BrowserRetryCompletion<Output, Error> {
    match result {
        Ok(Some(output)) if matches!(remaining, Some(nanos) if nanos > 0) => {
            BrowserRetryCompletion::Recovered(output)
        }
        Err(error) => BrowserRetryCompletion::StoreError(error),
        Ok(_) => BrowserRetryCompletion::RequireSignIn,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserVerificationError<Error> {
    Retry(BrowserRetryCause),
    Store(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserVerificationPlan<Output, Error> {
    Verified(Output),
    StoreError(Error),
    Retry {
        cause: BrowserRetryCause,
        counter: &'static str,
    },
}

// Rule — Preserve initial success or store failure and use the retry counter for the original custody cause.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures browser_verification_plan_rule(observed, plan),
))]
pub fn browser_verification_plan<Output, Error>(
    observed: Result<Output, BrowserVerificationError<Error>>,
) -> BrowserVerificationPlan<Output, Error> {
    match observed {
        Ok(output) => BrowserVerificationPlan::Verified(output),
        Err(BrowserVerificationError::Store(error)) => BrowserVerificationPlan::StoreError(error),
        Err(BrowserVerificationError::Retry(cause)) => {
            let counter = match cause {
                BrowserRetryCause::Rotation => "cma_browser_cookie_rotation_total",
                BrowserRetryCause::Publication | BrowserRetryCause::Consumption => {
                    "cma_browser_cookie_publication_recovery_total"
                }
            };
            BrowserVerificationPlan::Retry { cause, counter }
        }
    }
}

// Rule — The point reader returns the original login, with no joined subject observation.
#[cfg_attr(verus_keep_ghost, verus_spec(observed =>
    ensures browser_point_login_rule(login, observed),
))]
pub fn browser_point_login<Login, Subject>(login: Option<Login>) -> Option<(Login, Option<Subject>)> {
    match login {
        Some(login) => Some((login, None)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserSubjectRead<SubjectRequest, Subject> {
    UseJoined(Option<Subject>),
    Lookup(SubjectRequest),
}

// Rule — Use the original joined observation when enabled. Otherwise read the subject addressed by the login.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures browser_subject_read_rule(joined_enabled, subject, joined, read),
))]
pub fn browser_subject_read<SubjectRequest, Subject>(
    joined_enabled: bool,
    subject: SubjectRequest,
    joined: Option<Subject>,
) -> BrowserSubjectRead<SubjectRequest, Subject> {
    if joined_enabled {
        BrowserSubjectRead::UseJoined(joined)
    } else {
        BrowserSubjectRead::Lookup(subject)
    }
}

// Rule — A retry may release its original request only when it also carries the original receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures browser_retry_receipt_rule(observed, selected),
))]
pub fn browser_retry_receipt<Request, Receipt>(
    observed: Option<(Request, Option<Receipt>)>,
) -> Option<(Request, Option<Receipt>)> {
    match observed {
        Some((request, Some(receipt))) => Some((request, Some(receipt))),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserLoginRead<Address> {
    Joined(Address),
    Point(Address),
}

// Rule — The configured reader keeps the exact addressed login in either path.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures browser_login_read_rule(joined, address, read),
))]
pub fn browser_login_read<Address>(joined: bool, address: Address) -> BrowserLoginRead<Address> {
    if joined {
        BrowserLoginRead::Joined(address)
    } else {
        BrowserLoginRead::Point(address)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserRefreshPlan {
    RejectSubject,
    VerifyCurrent,
    RefreshThenVerify,
}

// Rule — Refuse a different subject before either verifying or refreshing the stored session.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures browser_refresh_plan_rule(login, stored, read_only, plan),
))]
pub fn browser_refresh_plan(login: &str, stored: &str, read_only: bool) -> BrowserRefreshPlan {
    if login != stored {
        BrowserRefreshPlan::RejectSubject
    } else if read_only {
        BrowserRefreshPlan::VerifyCurrent
    } else {
        BrowserRefreshPlan::RefreshThenVerify
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserSessionRelease<Request, Receipt> {
    Refuse,
    Request(Request),
    WithReceipt { request: Request, receipt: Receipt },
}

// Rule — Release the original request and retain its verification receipt if one was produced.
#[cfg_attr(verus_keep_ghost, verus_spec(release =>
    ensures browser_session_release_rule(verified, release),
))]
pub fn browser_session_release<Request, Receipt>(
    verified: Option<(Request, Option<Receipt>)>,
) -> BrowserSessionRelease<Request, Receipt> {
    match verified {
        None => BrowserSessionRelease::Refuse,
        Some((request, None)) => BrowserSessionRelease::Request(request),
        Some((request, Some(receipt))) => BrowserSessionRelease::WithReceipt { request, receipt },
    }
}

// Rule — A current login without a subject record retains its identity and grants no capabilities.
#[cfg_attr(verus_keep_ghost, verus_spec(caller =>
    ensures browser_retained_caller_rule(subject, caller),
))]
pub fn browser_retained_caller(subject: Option<SubjectId>) -> Option<Caller> {
    match subject {
        Some(subject) => Some(Caller::new(subject, Authorization::none())),
        None => None,
    }
}
