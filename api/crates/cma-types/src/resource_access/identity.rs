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
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == ordinary_subject_spec(self)))]
    pub fn ordinary_subject(&self) -> Option<&SubjectId> {
        let (kind, subject, delegation) = actor_attribution_inputs(self);
        let trimmed = match subject {
            Some(id) if crate::text::nonblank(id.as_str()) => 1,
            _ => 0,
        };
        let facts = match delegation {
            Some(id) => {
                let bytes = crate::text::byte_len(id);
                Some(Delegation {
                    bytes,
                    trimmed: if crate::text::trimmed(id) { bytes } else { 0 },
                    controls: crate::text::contains_control(id),
                })
            }
            None => None,
        };
        if ordinary(kind, trimmed, facts) {
            subject
        } else {
            None
        }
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
            let delegation = delegation_id.as_ref().map(
                #[cfg_attr(verus_keep_ghost, verus_spec(out: (&str) => ensures out@ == value@))]
                |value: &String| value.as_str(),
            );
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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ResourceOwner { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ResourceOwner { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ResourceActor { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ResourceActor { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
