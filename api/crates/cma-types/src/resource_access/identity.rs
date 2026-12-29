//! Durable attribution types; identity fields alone never establish authority.

use crate::{LaunchId, SubjectId};
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ResourceOwner {
    Person { subject: SubjectId },
    Organization { subject: SubjectId },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum ResourceActor {
    Human {
        subject: SubjectId,
    },
    Api {
        subject: SubjectId,
        delegation_id: Option<String>,
    },
    Trigger {
        subject: SubjectId,
        launch_id: LaunchId,
    },
    Channel {
        bridge_id: String,
        grant_id: String,
        platform: String,
        chat_id: String,
        sender_id: String,
    },
}

impl ResourceActor {
    /// Structural attribution only. Authentication must verify any delegation
    /// before constructing a trusted CallerContext or authorizing execution.
    // formal: core — Attribute only nonblank human or API subjects with an absent or valid delegation ID. | resource_access::identity::ordinary
    pub fn ordinary_subject(&self) -> Option<&SubjectId> {
        let (kind, subject, delegation) = actor_attribution_inputs(self);
        let trimmed = subject.map_or(0, |s| s.as_str().trim().len());
        let facts = delegation.map(|id| Delegation {
            bytes: id.len(),
            trimmed: id.trim().len(),
            controls: id.chars().any(char::is_control),
        });
        ordinary(kind, trimmed, facts).then_some(subject).flatten()
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures actor_attribution_fields(actor, r)))]
pub fn actor_attribution_inputs(
    actor: &ResourceActor,
) -> (ActorKind, Option<&SubjectId>, Option<&str>) {
    match actor {
        ResourceActor::Human { subject } => (ActorKind::Human, Some(subject), None),
        ResourceActor::Api {
            subject,
            delegation_id,
        } => {
            let delegation = match delegation_id.as_ref() {
                Some(value) => Some(value.as_str()),
                None => None,
            };
            (ActorKind::Api, Some(subject), delegation)
        }
        ResourceActor::Trigger { subject, .. } => (ActorKind::Trigger, Some(subject), None),
        ResourceActor::Channel { .. } => (ActorKind::Channel, None, None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActorKind {
    Human,
    Api,
    Trigger,
    Channel,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Delegation {
    pub bytes: usize,
    pub trimmed: usize,
    pub controls: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures ordinary_result(kind, subject, delegation, r)))]
pub fn ordinary(kind: ActorKind, subject: usize, delegation: Option<Delegation>) -> bool {
    subject != 0
        && match kind {
            ActorKind::Human => true,
            ActorKind::Api => match delegation {
                None => true,
                Some(id) => {
                    id.bytes != 0 && id.bytes <= 256 && id.trimmed == id.bytes && !id.controls
                }
            },
            ActorKind::Trigger | ActorKind::Channel => false,
        }
}
