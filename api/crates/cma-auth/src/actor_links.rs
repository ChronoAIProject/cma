//! Persistent sender mapping and public, secret-free status.
use layer2_core::{bots::BotError, StoreError, SubjectId};
use serde::{Deserialize, Serialize};

use super::{profile::Profile, SecretDigest};
use crate::actor_rules::{
    self, actor_record_checks, actor_record_key_matches, ActorAuthority, ActorLinkFacts,
    ActorOriginFacts, ActorRecordCheck, BrowserConsentFacts,
};
pub use crate::actor_rules::{ActorActivation, ActorGrant, ActorGrantScope};
use crate::actor_wakeup_rules::{wakeup_authority_matches, ActorIdentity, OriginIdentity};
pub use crate::actor_wakeup_rules::{ActorWakeup, ActorWakeupState};

/// Supplied only after authenticating and normalizing the ingress event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventActor {
    pub binding_id: String,
    pub channel_id: String,
    pub conversation_id: String,
    pub actor_id: String,
    pub platform: String,
}
impl EventActor {
    // formal: no decision — Borrow the five stored sender fields in order.
    pub(crate) fn wakeup_identity(&self) -> ActorIdentity<'_> {
        ActorIdentity {
            binding: &self.binding_id,
            channel: &self.channel_id,
            conversation: &self.conversation_id,
            actor: &self.actor_id,
            platform: &self.platform,
        }
    }

    // formal: core — Validate the five original sender fields before the existing JSON and digest codec. | actor_rules::actor_sender_identity_allowed
    pub fn key(&self) -> Result<String, StoreError> {
        // The verified CMAEG sender identifiers can include sealed references; the platform tag has its own local bound.
        if !actor_rules::actor_sender_identity_allowed(&self.wakeup_identity()) {
            return Err(StoreError::Malformed("event actor is invalid".into()));
        }
        let value = serde_json::to_string(self).map_err(|_| unavailable())?;
        Ok(digest("event-actor-link", &value))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ActorCandidate {
    pub subject: SubjectId,
    pub profile: Profile,
}
#[derive(Debug, Clone, Serialize)]
pub struct ActorLinkStatus {
    pub link_id: String,
    pub revision: u64,
    pub login_url: Option<String>,
    pub candidate: Option<ActorCandidate>,
    pub grant_id: Option<String>,
}
/// Retained only from a verified event and CMA's resolved provider conversation.
/// Never deserialize this structure from a model's claimed routing identifiers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLinkOrigin {
    pub binding_generation: u64,
    pub provider_conversation_id: String,
    pub agent_id: layer2_core::AgentId,
    pub worktree_id: layer2_core::WorktreeId,
    pub source_event: layer2_core::sandbox::agent_io::ExternalEventContext,
    pub reply_target_ref: String,
    pub reply_expires_at: u64,
}
impl ActorLinkOrigin {
    // formal: no decision — Borrow the origin metadata. The caller compares the JSON payload through serde_json.
    pub(crate) fn wakeup_identity(&self) -> OriginIdentity<'_> {
        OriginIdentity {
            binding_generation: self.binding_generation,
            provider_conversation: &self.provider_conversation_id,
            agent: self.agent_id.as_str(),
            worktree: self.worktree_id.as_str(),
            source_provider_conversation: self.source_event.provider_conversation_id.as_deref(),
            source: &self.source_event.source_id,
            source_conversation: &self.source_event.conversation_id,
            source_event: &self.source_event.event_id,
            source_reference: &self.source_event.reference,
            reply_target: &self.reply_target_ref,
            reply_expires_at: self.reply_expires_at,
        }
    }

    // ExternalEventContext::validate calls the Conversation Types field and payload contract.
    // formal: core — Retain the result of source validation and require the normalized origin custody only on success. | actor_rules::ActorOriginFacts::validate_after_source
    pub fn validate(&self, actor: &EventActor) -> Result<(), StoreError> {
        let source = self.source_event.validate();
        ActorOriginFacts {
            binding_generation: self.binding_generation,
            provider_conversation: &self.provider_conversation_id,
            sandbox_agent: self.agent_id.as_str(),
            worktree: self.worktree_id.as_str(),
            event_channel: &self.source_event.source_id,
            actor_channel: &actor.channel_id,
            event_conversation: &self.source_event.conversation_id,
            actor_conversation: &actor.conversation_id,
            event_provider_conversation: self.source_event.provider_conversation_id.as_deref(),
            reply_ref: &self.reply_target_ref,
            reply_expires_at: self.reply_expires_at,
        }
        .validate_after_source(source)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLoginIntent {
    pub link_id: String,
    pub actor_key: String,
    pub revision: u64,
}

/// This encrypted evidence is produced only by the consumed PKCE callback.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorBrowserConsent {
    pub attempt_digest: String,
    pub browser_digest: String,
    pub csrf_token: String,
    pub review_revision: u64,
    pub approved_at: Option<u64>,
}

#[derive(Clone)]
pub struct ActorWakeupNotification {
    pub notification_id: String,
    pub grant: ActorGrant,
    pub actor: EventActor,
    pub origin: ActorLinkOrigin,
    pub lease_holder: String,
}
#[derive(Debug, Clone)]
pub struct ActorWakeupCandidate {
    pub grant_id: String,
    pub notification_id: String,
}

/// Encrypted by the auth store. The confirmation secret is retained only as a hash.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActorLinkRecord {
    pub actor_key: String,
    pub actor: EventActor,
    pub link_id: String,
    pub revision: u64,
    pub expires_at: u64,
    pub subject: Option<SubjectId>,
    pub incarnation: Option<String>,
    pub profile: Profile,
    pub confirmation_digest: Option<String>,
    pub confirmation_failures: u8,
    pub active: bool,
    pub revoked: bool,
    pub renewed_at: u64,
    #[serde(default)]
    pub activation: ActorActivation,
    #[serde(default)]
    pub browser_consent: Option<ActorBrowserConsent>,
    #[serde(default)]
    pub origin: Option<ActorLinkOrigin>,
    #[serde(default)]
    pub wakeup: Option<ActorWakeup>,
}
impl std::fmt::Debug for ActorLinkRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActorLinkRecord")
            .field("link_id", &self.link_id)
            .field("revision", &self.revision)
            .field("active", &self.active)
            .field("revoked", &self.revoked)
            .finish_non_exhaustive()
    }
}
impl ActorLinkRecord {
    // formal: no decision — Borrow the stored actor authority fields.
    pub(crate) fn authority(&self) -> ActorAuthority<'_> {
        ActorAuthority {
            active: self.active,
            revoked: self.revoked,
            link_id: &self.link_id,
            subject: self.subject.as_ref(),
            incarnation: self.incarnation.as_deref(),
            activation: &self.activation,
        }
    }

    /// Worker leases/renewal timestamps may change without changing authority.
    // formal: core — Borrow the original stored authority and sender of each link for the proved recheck. | actor_wakeup_rules::wakeup_authority_matches
    pub fn same_active_authority(&self, other: &Self) -> bool {
        wakeup_authority_matches(
            &self.authority(),
            &self.actor.wakeup_identity(),
            &other.authority(),
            &other.actor.wakeup_identity(),
        )
    }

    // Validate the actor key and fields before applying the origin, consent and wakeup checks. The first error short-circuits.
    // formal: core — Perform the proved record checks on the original evidence in order. | actor_rules::actor_record_checks
    pub fn validate(&self) -> Result<(), StoreError> {
        ActorLinkFacts {
            actor_key_matches: actor_record_key_matches(&self.actor_key, &self.actor.key()?),
            authority: self.authority(),
            revision: self.revision,
            confirmation_digest: self.confirmation_digest.as_deref(),
            consent_approved: self
                .browser_consent
                .as_ref()
                .is_some_and(|consent| consent.approved_at.is_some()),
        }
        .validate()?;
        for check in actor_record_checks(
            self.origin.as_ref(),
            self.browser_consent.as_ref(),
            self.wakeup.as_ref(),
        )
        .into_iter()
        .flatten()
        {
            match check {
                ActorRecordCheck::Origin(origin) => origin.validate(&self.actor)?,
                ActorRecordCheck::Consent(consent) => BrowserConsentFacts {
                    activation: &self.activation,
                    has_subject: self.subject.is_some(),
                    attempt_digest: &consent.attempt_digest,
                    browser_digest: &consent.browser_digest,
                    csrf_token: &consent.csrf_token,
                    review_revision: consent.review_revision,
                    revision: self.revision,
                }
                .validate()?,
                ActorRecordCheck::Wakeup(wakeup) => {
                    actor_rules::validate_wakeup(self.origin.is_some(), &wakeup.notification_id)?;
                }
            }
        }
        Ok(())
    }

    // formal: core — Use the proved grant selection and exact field copy, translating an absent grant to Forbidden. | actor_rules::ActorAuthority::grant | actor_rules::GrantFields::to_owned_grant
    pub fn grant(&self) -> Result<ActorGrant, BotError> {
        let authority = self.authority();
        let grant = authority.grant().ok_or(BotError::Forbidden)?;
        Ok(grant.to_owned_grant())
    }
}

pub use crate::actor_rules::opaque;

pub fn digest(domain: &str, value: &str) -> String {
    SecretDigest::identify(domain, value)
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
pub fn unavailable() -> StoreError {
    StoreError::Unavailable("actor link store is unavailable".into())
}
