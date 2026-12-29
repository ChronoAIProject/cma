#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("share_links_spec.rs");
use super::recipients::{self, Audience, IdFacts};
use super::ResourceShare;
use crate::SubjectId;
use recipient_input_selection::{
    share_link_accepted_inputs, share_link_audience_inputs, AudienceInputs,
};
use serde::{Deserialize, Serialize};

pub(super) mod recipient_input_selection;

#[cfg(test)]
mod audience_fact_pins;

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
    // formal: core — Allow public access, one valid organization or 1 to 100 distinct valid users with IDs of at most 128 bytes. | resource_access::recipients::audience
    pub fn validate(&self) -> bool {
        let (kind, ids) = self.facts();
        recipients::audience(kind, &ids)
    }

    // formal: core — Convert the selected audience to its tag and exact recipient facts. | resource_access::share_links::recipient_input_selection::share_link_audience_inputs
    fn facts(&self) -> (Audience, Vec<IdFacts<'_>>) {
        match share_link_audience_inputs(self) {
            AudienceInputs::Public => (Audience::Public, Vec::new()),
            AudienceInputs::Organization(organization_id) => {
                (Audience::Organization, vec![id_facts(organization_id)])
            }
            AudienceInputs::Users(subjects) => {
                (Audience::Users, subjects.iter().map(id_facts).collect())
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
    // formal: core — Convert the audience, accepted subjects and digest, then validate those facts. | resource_access::recipients::link
    pub fn validate(&self) -> bool {
        let (kind, ids) = self.audience.facts();
        let accepted: Vec<_> = share_link_accepted_inputs(self)
            .iter()
            .map(id_facts)
            .collect();
        recipients::link(kind, &ids, self.token_sha256.as_bytes(), &accepted)
    }
}

// formal: no decision — Pass raw ID bytes and their trimmed byte length to recipient checks.
fn id_facts(id: &SubjectId) -> IdFacts<'_> {
    IdFacts {
        bytes: id.as_str().as_bytes(),
        trimmed: id.as_str().trim().len(),
    }
}

// formal: core — Accept exactly 64 lowercase hexadecimal bytes. | resource_access::recipients::lower_hex64
pub fn digest_valid(digest: &str) -> bool {
    recipients::lower_hex64(digest.as_bytes())
}

impl ResourceShare {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == incoming_recipient(self, subject, organizations)))]
    pub fn incoming_for(&self, subject: &SubjectId, organizations: &[SubjectId]) -> bool {
        match &self.link {
            Some(link) => {
                let member = link.audience.organization().map(
                    #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == listed(organizations@, *org)))]
                    |org| organizations.contains(org),
                );
                recipients::incoming(
                    true,
                    link.accepted_subjects.contains(subject),
                    member,
                    false,
                )
            }
            None => recipients::incoming(
                false,
                false,
                None,
                organizations.contains(&self.target_org_id),
            ),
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
