//! Authority checks for direct personal keys on account and Bot routes.

pub mod owner_refusal;
pub mod service_connection;

use cma_types::SubjectId;
use crate::{
    owner_grant_fence::OwnerGrantCredential,
    rules::{browser_expiry_is_live, is_agent_key},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("account_access_rules_spec.rs");

// Rule — Expose the exact key ID only for an independent, unbound and fully identified key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_key_identity_rule(independent_expiry, bound, id, has_digest, result)))]
pub fn account_key_identity<T>(
    independent_expiry: Option<Option<T>>,
    bound: bool,
    id: Option<&str>,
    has_digest: bool,
) -> Option<(&str, Option<T>)> {
    match (independent_expiry, id) {
        (Some(expiry), Some(id)) if !bound && has_digest => Some((id, expiry)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AccountReadRoute {
    Refuse,
    Session,
    Audit,
}

// Rule — A direct key may read only the exact GET account routes, and export requires Sandbox access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_read_route_rule(method, path, verified_proxy, direct_key, can_export, result)))]
pub fn account_read_route(
    method: &str,
    path: &str,
    verified_proxy: bool,
    direct_key: bool,
    can_export: bool,
) -> AccountReadRoute {
    if method != "GET" || verified_proxy || !direct_key {
        return AccountReadRoute::Refuse;
    }
    if path == "/auth/session" {
        AccountReadRoute::Session
    } else if path == "/api/v1/account/quota"
        || path == "/api/v1/account/legal-consent"
        || path == "/api/v1/account/deletion"
        || can_export
            && (path == "/api/v1/account/privacy-export"
                || path == "/api/v1/account/privacy-export/agents/{id}/transcript")
    {
        AccountReadRoute::Audit
    } else {
        AccountReadRoute::Refuse
    }
}

// Rule — Only owner sessions can supply deletion write authority. An eligible key may read deletion status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_read_access_rule(owner, key_read, method, path, result)))]
pub fn deletion_read_access(owner: bool, key_read: bool, method: &str, path: &str) -> bool {
    owner || (key_read && method == "GET" && path == "/api/v1/account/deletion")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BotKeyRoute {
    Refuse,
    ReadLocally,
    VerifyLogin,
    AttachLogin,
}

// Rule — Management capability is required, and only inline creation carries the renewable login.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_key_route_rule(method, route, can_manage, result)))]
pub fn bot_key_route(method: &str, route: &str, can_manage: bool) -> BotKeyRoute {
    if !can_manage {
        BotKeyRoute::Refuse
    } else if (method == "GET" || method == "HEAD")
        && (route == "/api/v1/bots" || route == "/api/v1/bots/{bot_id}")
    {
        BotKeyRoute::ReadLocally
    } else if method == "POST" && route == "/api/v1/bots" {
        BotKeyRoute::AttachLogin
    } else {
        BotKeyRoute::VerifyLogin
    }
}

// Rule — A stored or resolved subject must match the exact identity that requested the lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lookup_subject_rule(expected, observed, result)))]
pub fn matches_lookup_subject(expected: &SubjectId, observed: &SubjectId) -> bool {
    expected.as_str() == observed.as_str()
}

/// Who answers for the person that asks for a creation outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LookupAuthority {
    /// The stored sign-in of this person.
    StoredOwner,
    /// The signed statement of this person alone.
    Statement,
    Refuse,
}

// Rule — A stored sign-in of the same person always answers for itself. Without one only the signed statement of that person can answer, and the sign-in of another person never does.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lookup_authority_rule(person, stored, result)))]
pub fn lookup_authority(person: bool, stored: Option<bool>) -> LookupAuthority {
    match stored {
        Some(true) => LookupAuthority::StoredOwner,
        Some(false) => LookupAuthority::Refuse,
        None => {
            if person {
                LookupAuthority::Statement
            } else {
                LookupAuthority::Refuse
            }
        }
    }
}

// Rule — A creation outcome may only be returned under the same owner, same key and live Sandbox capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_key_readback_rule(owner, observed_owner, key_id, observed_key, sandbox_access, result)))]
pub fn creation_key_readback(
    owner: &SubjectId,
    observed_owner: &SubjectId,
    key_id: &str,
    observed_key: Option<&str>,
    sandbox_access: bool,
) -> bool {
    let key_matches = match observed_key {
        Some(observed) => observed == key_id,
        None => false,
    };
    matches_lookup_subject(owner, observed_owner) && key_matches && sandbox_access
}

// Rule — Show export only to the same eligible caller under current owner or account-read authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures privacy_export_visible_rule(caller, owner, reader, erasing, enabled, sandbox_access, result)))]
pub fn privacy_export_visible(
    caller: &SubjectId,
    owner: Option<&SubjectId>,
    reader: Option<&SubjectId>,
    erasing: bool,
    enabled: bool,
    sandbox_access: bool,
) -> bool {
    let owner_matches = match owner {
        Some(owner) => owner.as_str() == caller.as_str(),
        None => false,
    };
    let reader_matches = match reader {
        Some(reader) => reader.as_str() == caller.as_str(),
        None => false,
    };
    !erasing && enabled && sandbox_access && (owner_matches || reader_matches)
}

// Rule — Attribute subscription decisions to the exact scoped caller and carry only an agent-key ID for hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_audit_rule(person, signed, key_id, result)))]
pub fn subscription_audit(
    person: bool,
    signed: bool,
    key_id: Option<&str>,
) -> Option<(&'static str, Option<&str>)> {
    if person {
        Some((if signed { "signed_person" } else { "owner" }, None))
    } else if let Some(id) = key_id {
        Some(("agent_key", Some(id)))
    } else {
        None
    }
}

// Rule — No expiry stays live; an expiry must be strictly later than the observed time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_expiry_rule(remaining, result)))]
pub fn optional_expiry_live(remaining: Option<Option<u128>>) -> bool {
    match remaining {
        None => true,
        Some(Some(nanos)) => nanos > 0,
        Some(None) => false,
    }
}

// Rule — An absent capability ceiling leaves the owner check to the live credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_ceiling_rule(live, ceiling, result)))]
pub fn creation_ceiling_allows(live: bool, ceiling: Option<bool>) -> bool {
    live && ceiling != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreationRecheck {
    None,
    Standing,
    StandingAndKey,
}

// Rule — Recheck standing after successful and conflicting readbacks. A key must also be re-resolved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_recheck_rule(status, key, result)))]
pub fn creation_recheck(status: u16, key: bool) -> CreationRecheck {
    if matches!(status, 200..=299 | 409) {
        if key {
            CreationRecheck::StandingAndKey
        } else {
            CreationRecheck::Standing
        }
    } else {
        CreationRecheck::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalScopeRefusal {
    ConnectionRequired,
    OwnerRequired,
    Unavailable,
    Forbidden,
}

// Rule — Keep a missing scope connection, missing owner authority and retryable issuer refusal distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_scope_refusal_rule(missing_grant, unavailable, status, result)))]
pub fn approval_scope_refusal(
    missing_grant: bool,
    unavailable: bool,
    status: Option<u16>,
) -> ApprovalScopeRefusal {
    if missing_grant || status == Some(409) {
        ApprovalScopeRefusal::ConnectionRequired
    } else if status == Some(401) {
        ApprovalScopeRefusal::OwnerRequired
    } else if unavailable || matches!(status, Some(429 | 500..=599)) {
        ApprovalScopeRefusal::Unavailable
    } else {
        ApprovalScopeRefusal::Forbidden
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BotScopeOutcome {
    Allow,
    Forbidden,
    Unavailable,
}

// Rule — Scope refusal denies Bot admission; transient authority failure and timeout remain retryable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_scope_outcome_rule(provider_result, result)))]
pub fn bot_scope_outcome(provider_result: Option<Result<(), bool>>) -> BotScopeOutcome {
    match provider_result {
        Some(Ok(())) => BotScopeOutcome::Allow,
        Some(Err(false)) => BotScopeOutcome::Forbidden,
        Some(Err(true)) | None => BotScopeOutcome::Unavailable,
    }
}

// formal: core — Convert the clock observation to the exact remaining duration. | account_access_rules::optional_expiry_live
pub(crate) fn observed_expiry_live(expires_at: Option<std::time::SystemTime>) -> bool {
    optional_expiry_live(expires_at.map(|end| {
        end.duration_since(std::time::SystemTime::now())
            .ok()
            .map(|remaining| remaining.as_nanos())
    }))
}

// Rule — A direct key may use only the grant status read and the owner link request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_key_route_rule(method, path, result)))]
pub fn owner_link_key_route(method: &str, path: &str) -> bool {
    (method == "GET" && path == "/auth/service-authorization")
        || (method == "POST" && path == "/auth/service-authorization/start")
}

// Rule — An owner link carries one full SHA-256 digest and at most the skills catalog purpose.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_selectors_rule(digest_bytes, purpose, result)))]
pub fn owner_link_selectors(digest_bytes: usize, purpose: Option<&str>) -> bool {
    let known_purpose = match purpose {
        Some(purpose) => purpose == "skill_catalog",
        None => true,
    };
    digest_bytes == 64 && known_purpose
}

// Rule — Unreadable consent is unknown, and authorized means that no service is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_status_rule(unreadable, missing, result)))]
pub fn owner_link_status(unreadable: bool, missing: bool) -> &'static str {
    if unreadable {
        "unknown"
    } else if missing {
        "authorization_required"
    } else {
        "authorized"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerReview {
    Changed,
    Show,
    Begin,
}

// Rule — Consent begins only on a current link, when the owner confirms the exact services shown and one is still missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_review_rule(link_current, confirmed, missing, result)))]
pub fn owner_review(link_current: bool, confirmed: Option<bool>, missing: bool) -> OwnerReview {
    if !link_current {
        return OwnerReview::Changed;
    }
    match confirmed {
        None => OwnerReview::Show,
        Some(true) if missing => OwnerReview::Begin,
        Some(_) => OwnerReview::Changed,
    }
}

// Rule — A person whom NyxID vouches for, with no Agent binding, may read only the exact account limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_person_quota_rule(verified_proxy, person, bound, method, path, result)))]
pub fn signed_person_reads_quota(
    verified_proxy: bool,
    person: bool,
    bound: bool,
    method: &str,
    path: &str,
) -> bool {
    verified_proxy && person && !bound && method == "GET" && path == "/api/v1/account/quota"
}

// Creation receipt authority is read in order. A missing observation requests
// the next read, and a refusal stops the sequence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookupRefusal {
    Unauthorized,
    Forbidden,
    Unavailable,
}

use LookupRefusal::{Forbidden, Unauthorized, Unavailable};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StatementResult<'a> {
    Rejected,
    Unavailable,
    Verified {
        subject: &'a SubjectId,
        person: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Login<'a> {
    pub subject: &'a SubjectId,
    pub remaining: Option<u128>,
}

/// The outer option distinguishes a read still to be made from a missing row.
pub type Read<T> = Option<Result<Option<T>, ()>>;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub proof_required: bool,
    pub resource_header: bool,
    /// No header, an invalid header, or the exact parsed assertion.
    pub statement: Option<Option<&'a str>>,
    pub verifier: bool,
    pub bearer: Option<&'a str>,
    pub trusted: bool,
    pub cookie: Option<&'a str>,
    pub identity: Option<StatementResult<'a>>,
    pub key: Read<(&'a SubjectId, Option<&'a str>)>,
    pub login: Read<Login<'a>>,
    pub owner: Read<&'a SubjectId>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReaderAction<'a> {
    VerifyStatement(&'a str),
    ResolveKey,
    ReadLogin(&'a str),
    ReadOwner(&'a SubjectId),
    ReadyStatement,
    ReadyKey,
    ReadyBrowser,
}

// Rule — Reject unsafe proxy ingress first, then use only the selected credential and its own read results.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_reader_rule(reader, result)))]
pub fn creation_reader_decision<'a>(
    reader: &Reader<'a>,
) -> Result<ReaderAction<'a>, LookupRefusal> {
    if reader.proof_required && (reader.statement.is_some() || reader.resource_header) {
        return Err(Unauthorized);
    }
    if let Some(statement) = reader.statement {
        let Some(token) = statement else {
            return Err(Unauthorized);
        };
        if !reader.verifier {
            return Err(Unauthorized);
        }
        return match reader.identity {
            None => Ok(ReaderAction::VerifyStatement(token)),
            Some(StatementResult::Rejected) => Err(Unauthorized),
            Some(StatementResult::Unavailable) => Err(Unavailable),
            Some(StatementResult::Verified { subject, person }) => match reader.owner {
                None => Ok(ReaderAction::ReadOwner(subject)),
                Some(Err(())) => Err(Unavailable),
                Some(Ok(Some(owner))) if matches_lookup_subject(subject, owner) => {
                    Ok(ReaderAction::ReadyStatement)
                }
                Some(Ok(None)) if person => Ok(ReaderAction::ReadyStatement),
                Some(Ok(_)) => Err(Forbidden),
            },
        };
    }
    if let Some(token) = reader.bearer {
        if !is_agent_key(token) {
            return Err(Forbidden);
        }
        return match reader.key {
            None => Ok(ReaderAction::ResolveKey),
            Some(Err(())) => Err(Unavailable),
            Some(Ok(None)) => Err(Unauthorized),
            Some(Ok(Some((_, None)))) => Err(Forbidden),
            Some(Ok(Some((subject, Some(_))))) => match reader.owner {
                None => Ok(ReaderAction::ReadOwner(subject)),
                Some(Err(())) => Err(Unavailable),
                Some(Ok(Some(owner))) if matches_lookup_subject(subject, owner) => {
                    Ok(ReaderAction::ReadyKey)
                }
                Some(Ok(_)) => Err(Forbidden),
            },
        };
    }
    if reader.trusted {
        return Err(Unauthorized);
    }
    let Some(cookie) = reader.cookie else {
        return Err(Unauthorized);
    };
    let login = match reader.login {
        None => return Ok(ReaderAction::ReadLogin(cookie)),
        Some(Err(())) => return Err(Unavailable),
        Some(Ok(None)) => return Err(Unauthorized),
        Some(Ok(Some(login))) => login,
    };
    if !browser_expiry_is_live(login.remaining) {
        return Err(Unauthorized);
    }
    match reader.owner {
        None => Ok(ReaderAction::ReadOwner(login.subject)),
        Some(Err(())) => Err(Unavailable),
        Some(Ok(None)) => Err(Unauthorized),
        Some(Ok(Some(owner))) if matches_lookup_subject(login.subject, owner) => {
            Ok(ReaderAction::ReadyBrowser)
        }
        Some(Ok(Some(_))) => Err(Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OwnerGrant {
    pub personal: bool,
    pub sandbox: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerAction {
    VerifyProvider,
    Ready,
}

// Rule — Require usable retained tokens before verification and narrow the verified owner's permission to the request ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_stored_owner_rule(tokens, provider, ceiling, result)))]
pub fn creation_stored_owner(
    tokens: Option<&OwnerGrantCredential<'_>>,
    provider: Read<OwnerGrant>,
    ceiling: Option<bool>,
) -> Result<OwnerAction, LookupRefusal> {
    let Some(tokens) = tokens else {
        return Err(Unavailable);
    };
    if !browser_expiry_is_live(tokens.remaining_nanos) {
        return Err(Unavailable);
    }
    if !cma_types::nonblank(tokens.access_token) {
        return Err(Unavailable);
    }
    let grant = match provider {
        None => return Ok(OwnerAction::VerifyProvider),
        Some(Err(())) => return Err(Unavailable),
        Some(Ok(None)) => return Err(Forbidden),
        Some(Ok(Some(grant))) => grant,
    };
    if !grant.personal {
        return Err(Forbidden);
    }
    if !grant.sandbox {
        return Err(Forbidden);
    }
    if ceiling == Some(false) {
        return Err(Forbidden);
    }
    Ok(OwnerAction::Ready)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SessionLogin<'a> {
    pub expected_id: &'a [u8; 32],
    pub actual_id: &'a [u8; 32],
    pub expected_subject: &'a SubjectId,
    pub login: Login<'a>,
    pub has_current_owner: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Standing<'a> {
    pub initial: Option<Option<u128>>,
    pub ceiling: Option<bool>,
    pub has_owner: bool,
    pub has_session: bool,
    pub owner_check: Option<Result<(), LookupRefusal>>,
    pub standing: Option<Result<bool, ()>>,
    pub session: Read<SessionLogin<'a>>,
    pub custody: Option<Result<(), ()>>,
    pub statement_owner: Read<()>,
    pub final_expiry: Option<Option<Option<u128>>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StandingAction {
    VerifyOwner,
    ReadStanding,
    ReadSession,
    CheckSessionCustody,
    CheckOwnerCustody,
    RecheckStatement,
    CheckExpiry,
    Ready,
}

// Rule — Check initial authority, owner, standing, custody or continued absence, then the credential's final expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_standing_rule(input, result)))]
pub fn creation_standing(input: &Standing<'_>) -> Result<StandingAction, LookupRefusal> {
    if !optional_expiry_live(input.initial) {
        return Err(Forbidden);
    }
    if input.ceiling == Some(false) {
        return Err(Forbidden);
    }
    if input.has_owner {
        match input.owner_check {
            None => return Ok(StandingAction::VerifyOwner),
            Some(Err(error)) => return Err(error),
            Some(Ok(())) => {}
        }
    }
    match input.standing {
        None => return Ok(StandingAction::ReadStanding),
        Some(Err(())) => return Err(Unavailable),
        Some(Ok(true)) => return Err(Forbidden),
        Some(Ok(false)) => {}
    }
    if input.has_owner {
        if input.has_session {
            let session = match input.session {
                None => return Ok(StandingAction::ReadSession),
                Some(Err(())) => return Err(Unavailable),
                Some(Ok(None)) => return Err(Forbidden),
                Some(Ok(Some(session))) => session,
            };
            if !crate::custody_rules::custody_identity_matches(
                session.actual_id,
                session.expected_id,
            ) {
                return Err(Forbidden);
            }
            if !matches_lookup_subject(session.expected_subject, session.login.subject) {
                return Err(Forbidden);
            }
            if !browser_expiry_is_live(session.login.remaining) {
                return Err(Forbidden);
            }
            if !session.has_current_owner {
                return Err(Unavailable);
            }
            if input.custody.is_none() {
                return Ok(StandingAction::CheckSessionCustody);
            }
            if input.custody == Some(Err(())) {
                return Err(Unavailable);
            }
        } else if input.custody.is_none() {
            return Ok(StandingAction::CheckOwnerCustody);
        } else if input.custody == Some(Err(())) {
            return Err(Unavailable);
        }
    } else {
        match input.statement_owner {
            None => return Ok(StandingAction::RecheckStatement),
            Some(Err(())) => return Err(Unavailable),
            Some(Ok(Some(()))) => return Err(Unavailable),
            Some(Ok(None)) => {}
        }
    }
    match input.final_expiry {
        None => Ok(StandingAction::CheckExpiry),
        Some(remaining) if optional_expiry_live(remaining) => Ok(StandingAction::Ready),
        Some(_) => Err(Forbidden),
    }
}
