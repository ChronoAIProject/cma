//! Stored actor-link authority and grant selection.

use crate::actor_wakeup_rules::{wakeup_actor_matches, ActorIdentity};
use cma_types::{StoreError, SubjectId};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("actor_rules_spec.rs");

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActorActivation {
    #[default]
    LegacyChatProof,
    BrowserConsent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorGrantScope {
    BotManagement,
    OrdinaryCma,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct ActorGrant {
    pub grant_id: String,
    pub subject: SubjectId,
    pub credential_incarnation: String,
    pub scope: ActorGrantScope,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActorAuthority<'a> {
    pub active: bool,
    pub revoked: bool,
    pub link_id: &'a str,
    pub subject: Option<&'a SubjectId>,
    pub incarnation: Option<&'a str>,
    pub activation: &'a ActorActivation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GrantFields<'a> {
    pub link_id: &'a str,
    pub subject: &'a SubjectId,
    pub incarnation: &'a str,
    pub scope: ActorGrantScope,
}

impl GrantFields<'_> {
    // Rule — Copy the selected grant into its owned representation field by field.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_actor_grant_rule(self, &result)))]
    pub fn to_owned_grant(&self) -> ActorGrant {
        ActorGrant {
            grant_id: self.link_id.to_string(),
            subject: SubjectId(self.subject.as_str().to_string()),
            credential_incarnation: self.incarnation.to_string(),
            scope: self.scope,
        }
    }
}

impl<'a> ActorAuthority<'a> {
    // Rule — Preserve the exact identity and map each active, unrevoked activation to its own grant scope.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures actor_grant_rule(self, result)))]
    pub fn grant(&self) -> Option<GrantFields<'a>> {
        if !self.active || self.revoked {
            return None;
        }
        Some(GrantFields {
            link_id: self.link_id,
            subject: self.subject?,
            incarnation: self.incarnation?,
            scope: match self.activation {
                ActorActivation::LegacyChatProof => ActorGrantScope::BotManagement,
                ActorActivation::BrowserConsent => ActorGrantScope::OrdinaryCma,
            },
        })
    }

    // Rule — Authority agrees only while both links are live and their actor, identity and activation agree.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_actor_authority_rule(self, other, actor_matches, result)))]
    pub fn same_active(&self, other: &Self, actor_matches: bool) -> bool {
        self.active
            && other.active
            && !self.revoked
            && !other.revoked
            && self.link_id == other.link_id
            && actor_matches
            && same_subject(self.subject, other.subject)
            && same_optional_text(self.incarnation, other.incarnation)
            && matches!(
                (self.activation, other.activation),
                (
                    ActorActivation::LegacyChatProof,
                    ActorActivation::LegacyChatProof
                ) | (
                    ActorActivation::BrowserConsent,
                    ActorActivation::BrowserConsent
                )
            )
    }
}

// Rule — Two optional retained subjects agree exactly when their subject identities agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retained_subject_agrees(left, right)))]
fn same_subject(left: Option<&SubjectId>, right: Option<&SubjectId>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        _ => false,
    }
}

// Rule — Optional actor identity text agrees only when both are absent or both contain the same text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == optional_text_agrees(left, right)))]
fn same_optional_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ActorConfirmationEntry {
    CheckActiveCode,
    CheckPendingExpiry,
    Refuse,
}

// Rule — Only the original unrevoked legacy actor and subject can confirm at a valid revision.
#[cfg_attr(verus_keep_ghost, verus_spec(entry =>
    ensures actor_confirmation_entry_rule(authority, retained_actor, requested_actor,
        retained_revision, requested_revision, requested_subject, entry),
))]
pub fn actor_confirmation_entry(
    authority: &ActorAuthority<'_>,
    retained_actor: &ActorIdentity<'_>,
    requested_actor: &ActorIdentity<'_>,
    retained_revision: u64,
    requested_revision: u64,
    requested_subject: &SubjectId,
) -> ActorConfirmationEntry {
    if !matches!(authority.activation, ActorActivation::LegacyChatProof)
        || authority.revoked
        || !wakeup_actor_matches(retained_actor, requested_actor)
        || !matches!(authority.subject, Some(subject) if subject.as_str() == requested_subject.as_str())
    {
        return ActorConfirmationEntry::Refuse;
    }
    if authority.active {
        if requested_revision > 0 && requested_revision <= retained_revision {
            ActorConfirmationEntry::CheckActiveCode
        } else {
            ActorConfirmationEntry::Refuse
        }
    } else if requested_revision == retained_revision {
        ActorConfirmationEntry::CheckPendingExpiry
    } else {
        ActorConfirmationEntry::Refuse
    }
}

// Rule — A pending confirmation requires a strictly live deadline and a remaining failed attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures actor_confirmation_window_rule(expires_at, observed_at, failures, admitted),
))]
pub fn actor_confirmation_window(expires_at: u64, observed_at: u64, failures: u8) -> bool {
    expires_at > observed_at && crate::rules::confirmation_budget_available(failures)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ActorConfirmationAction {
    Refuse,
    ReuseAfterCustody,
    RecordFailure { revision: u64, failures: u8 },
    ActivateAfterCustody { revision: u64 },
}

// Rule — Match both original digests before reusing or activating a grant, and spend one failed pending attempt on mismatch.
// ActorLinkRecord::validate bounds the retained revision; actor_confirmation_window bounds failures before a pending plan.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    requires entry is CheckPendingExpiry ==> revision <= i64::MAX as u64 && failures < 5,
    ensures actor_confirmation_action_rule(entry, retained_digest, presented_digest, revision, failures, action),
))]
pub fn actor_confirmation_action(
    entry: ActorConfirmationEntry,
    retained_digest: Option<&str>,
    presented_digest: Option<&str>,
    revision: u64,
    failures: u8,
) -> ActorConfirmationAction {
    let valid = match (retained_digest, presented_digest) {
        (Some(retained), Some(presented)) => retained == presented,
        _ => false,
    };
    match entry {
        ActorConfirmationEntry::CheckActiveCode if valid => ActorConfirmationAction::ReuseAfterCustody,
        ActorConfirmationEntry::CheckPendingExpiry if valid => {
            ActorConfirmationAction::ActivateAfterCustody { revision: revision + 1 }
        }
        ActorConfirmationEntry::CheckPendingExpiry => ActorConfirmationAction::RecordFailure {
            revision: revision + 1,
            failures: failures + 1,
        },
        _ => ActorConfirmationAction::Refuse,
    }
}

// Rule — Check the actual sender fields with their byte limits before serializing an actor key.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures actor_sender_identity_rule(identity, allowed),
))]
pub fn actor_sender_identity_allowed(identity: &ActorIdentity<'_>) -> bool {
    actor_sender_field_allowed(identity.binding, 512)
        && actor_sender_field_allowed(identity.channel, 512)
        && actor_sender_field_allowed(identity.conversation, 512)
        && actor_sender_field_allowed(identity.actor, 512)
        && actor_sender_field_allowed(identity.platform, 32)
}

// Rule — Accept a nonempty field within its UTF-8 byte limit with no control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures actor_sender_field_rule(value, max_bytes, allowed),
))]
pub fn actor_sender_field_allowed(value: &str, max_bytes: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty() && bytes.len() <= max_bytes
        && value.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool =>
                ensures allowed == crate::actor_wakeup_rules::wakeup_scalar_allowed(scalar)))]
            |scalar: char| !matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}'),
        )
}

// Rule — A stored actor key must equal the key derived from its original sender.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures actor_record_key_rule(stored, derived, matches),
))]
pub fn actor_record_key_matches(stored: &str, derived: &str) -> bool {
    stored == derived
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ActorRecordCheck<O, C, W> {
    Origin(O),
    Consent(C),
    Wakeup(W),
}

// Rule — Check the original origin, browser consent and wakeup in that order, skipping absent records.
#[cfg_attr(verus_keep_ghost, verus_spec(checks =>
    ensures actor_record_checks_rule(origin, consent, wakeup, checks),
))]
pub fn actor_record_checks<O, C, W>(
    origin: Option<O>,
    consent: Option<C>,
    wakeup: Option<W>,
) -> [Option<ActorRecordCheck<O, C, W>>; 3] {
    [
        match origin {
            Some(origin) => Some(ActorRecordCheck::Origin(origin)),
            None => None,
        },
        match consent {
            Some(consent) => Some(ActorRecordCheck::Consent(consent)),
            None => None,
        },
        match wakeup {
            Some(wakeup) => Some(ActorRecordCheck::Wakeup(wakeup)),
            None => None,
        },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActorLinkFacts<'a> {
    pub actor_key_matches: bool,
    pub authority: ActorAuthority<'a>,
    pub revision: u64,
    pub confirmation_digest: Option<&'a str>,
    pub consent_approved: bool,
}

impl ActorLinkFacts<'_> {
    // Rule — Require retained actor identity and a representable revision, paired credentials,
    // and the appropriate confirmation evidence for a live link.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures actor_link_fields_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        let authority = &self.authority;
        let bad_incarnation = match authority.incarnation {
            Some(incarnation) => incarnation.is_empty(),
            None => false,
        };
        let bad_confirmation = match self.confirmation_digest {
            Some(digest) => !crate::rules::is_issued_token_format(digest),
            None => false,
        };
        let missing_confirmation = match authority.activation {
            ActorActivation::LegacyChatProof => self.confirmation_digest.is_none(),
            ActorActivation::BrowserConsent => !self.consent_approved,
        };
        if !self.actor_key_matches
            || !opaque(authority.link_id)
            || self.revision == 0
            || self.revision > i64::MAX as u64
            || authority.subject.is_some() != authority.incarnation.is_some()
            || bad_incarnation
            || authority.active
                && (authority.subject.is_none() || authority.revoked || missing_confirmation)
            || bad_confirmation
        {
            return Err(StoreError::Malformed(
                "actor link authority is invalid".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BrowserConsentFacts<'a> {
    pub activation: &'a ActorActivation,
    pub has_subject: bool,
    pub attempt_digest: &'a str,
    pub browser_digest: &'a str,
    pub csrf_token: &'a str,
    pub review_revision: u64,
    pub revision: u64,
}

impl BrowserConsentFacts<'_> {
    // Rule — Keep consent bound to browser activation, its recorded subject and an admitted review revision.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_consent_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        if !matches!(self.activation, ActorActivation::BrowserConsent)
            || !self.has_subject
            || !crate::rules::is_issued_token_format(self.attempt_digest)
            || !crate::rules::is_issued_token_format(self.browser_digest)
            || !opaque(self.csrf_token)
            || self.review_revision == 0
            || self.review_revision > self.revision
        {
            return Err(StoreError::Malformed(
                "browser delegation evidence is invalid".to_string(),
            ));
        }
        Ok(())
    }
}

// Rule — A wakeup requires a retained origin and a well-formed notification identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures actor_wakeup_rule(has_origin, notification_id, result)))]
pub fn validate_wakeup(has_origin: bool, notification_id: &str) -> Result<(), StoreError> {
    if !has_origin || !crate::rules::is_issued_token_format(notification_id) {
        return Err(StoreError::Malformed("actor wakeup is invalid".to_string()));
    }
    Ok(())
}

// Rule — An opaque actor-link identifier has exactly 32 hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == actor_opaque_id(value)))]
pub fn opaque(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 32 && bytes.iter().all(crate::rules::is_token_hex_byte)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActorOriginFacts<'a> {
    pub binding_generation: u64,
    pub provider_conversation: &'a str,
    pub sandbox_agent: &'a str,
    pub worktree: &'a str,
    pub event_channel: &'a str,
    pub actor_channel: &'a str,
    pub event_conversation: &'a str,
    pub actor_conversation: &'a str,
    pub event_provider_conversation: Option<&'a str>,
    pub reply_ref: &'a str,
    pub reply_expires_at: u64,
}

impl ActorOriginFacts<'_> {
    // Rule — A failed source validation always gives the original unavailable error before origin custody checks.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures actor_origin_source_rule(self, source, result),
    ))]
    pub fn validate_after_source<E>(&self, source: Result<(), E>) -> Result<(), StoreError> {
        if source.is_err() {
            return Err(StoreError::Unavailable("actor link store is unavailable".to_string()));
        }
        self.validate()
    }

    // Rule — Keep reply custody bound to its checked actor, provider conversation and resource identifiers.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures actor_origin_rule(self, result)))]
    pub fn validate(&self) -> Result<(), StoreError> {
        let mismatched_provider = match self.event_provider_conversation {
            Some(conversation) => conversation != self.provider_conversation,
            None => false,
        };
        let provider = self.provider_conversation.as_bytes();
        let reply = self.reply_ref.as_bytes();
        if self.binding_generation == 0
            || provider.is_empty()
            || provider.len() > 512
            || self.sandbox_agent.is_empty()
            || self.worktree.is_empty()
            || self.event_channel != self.actor_channel
            || self.event_conversation != self.actor_conversation
            || mismatched_provider
            || reply.is_empty()
            || reply.len() > 8192
            || self.reply_expires_at == 0
        {
            return Err(StoreError::Malformed(
                "actor link origin is invalid".to_string(),
            ));
        }
        Ok(())
    }
}
