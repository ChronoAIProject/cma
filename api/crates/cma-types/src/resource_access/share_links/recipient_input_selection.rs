use super::{AgentShareAudience, AgentShareLink};
use crate::SubjectId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recipient_input_selection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AudienceInputs<'a> {
    Public,
    Organization(&'a SubjectId),
    Users(&'a [SubjectId]),
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures share_link_audience_selection(audience, r)))]
pub fn share_link_audience_inputs(audience: &AgentShareAudience) -> AudienceInputs<'_> {
    match audience {
        AgentShareAudience::Public => AudienceInputs::Public,
        AgentShareAudience::Organization { organization_id } => {
            AudienceInputs::Organization(organization_id)
        }
        AgentShareAudience::Users { subjects } => {
            let subjects: &[SubjectId] = subjects;
            // Keep the first excess entry so the validator sees an oversized list.
            let end = subjects.len().min(101);
            AudienceInputs::Users(&subjects[..end])
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures share_link_accepted_selection(link, r)))]
pub fn share_link_accepted_inputs(link: &AgentShareLink) -> &[SubjectId] {
    let subjects: &[SubjectId] = &link.accepted_subjects;
    // Keep the first excess entry so the validator sees an oversized list.
    let end = subjects.len().min(1001);
    &subjects[..end]
}
