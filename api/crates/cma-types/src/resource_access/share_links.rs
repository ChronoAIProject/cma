#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_links_spec.rs");
use super::ResourceShare;
use crate::SubjectId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum AgentShareAudience {
    Public,
    Organization { organization_id: SubjectId },
    Users { subjects: Vec<SubjectId> },
}
impl AgentShareAudience {
    pub fn validate(&self) -> bool {
        let valid = |id: &SubjectId| {
            !id.as_str().trim().is_empty()
                && id.as_str().len() <= 128
                && id.as_str().trim() == id.as_str()
                && !id.as_str().bytes().any(|b| b.is_ascii_control())
        };
        match self {
            Self::Public => true,
            Self::Organization { organization_id } => valid(organization_id),
            Self::Users { subjects } => {
                !subjects.is_empty()
                    && subjects.len() <= 100
                    && subjects.iter().all(valid)
                    && subjects.iter().collect::<BTreeSet<_>>().len() == subjects.len()
            }
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures audience_org(self, r)))]
    pub fn organization(&self) -> Option<&SubjectId> {
        match self {
            Self::Organization { organization_id } => Some(organization_id),
            _ => None,
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == subject_allowed(self, subject)))]
    pub fn allows_subject(&self, subject: &SubjectId) -> bool {
        match self {
            Self::Users { subjects } => subjects.contains(subject),
            _ => true,
        }
    }
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentShareLink {
    pub audience: AgentShareAudience,
    pub token_sha256: String,
    /// Individual records belong to this link; revoking it invalidates every
    /// accepted recipient without changing another link to the same Agent.
    pub accepted_subjects: Vec<SubjectId>,
}
impl AgentShareLink {
    pub fn validate(&self) -> bool {
        self.audience.validate()
            && digest_valid(&self.token_sha256)
            && self.accepted_subjects.len() <= 1000
            && self.accepted_subjects.iter().all(|s| {
                !s.as_str().is_empty() && s.as_str().len() <= 128 && self.audience.allows_subject(s)
            })
            && self.accepted_subjects.iter().collect::<BTreeSet<_>>().len()
                == self.accepted_subjects.len()
    }
}
pub fn digest_valid(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl ResourceShare {
    pub fn incoming_for(&self, subject: &SubjectId, organizations: &[SubjectId]) -> bool {
        if let Some(link) = &self.link {
            link.accepted_subjects.contains(subject)
                && link
                    .audience
                    .organization()
                    .is_none_or(|org| organizations.contains(org))
        } else {
            organizations.contains(&self.target_org_id)
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures share_org(self, r)))]
    pub fn organization_recipient(&self) -> Option<&SubjectId> {
        match &self.link {
            Some(link) => link.audience.organization(),
            None => Some(&self.target_org_id),
        }
    }
}
