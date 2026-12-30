// Verification clients call the crate-private rules directly.
pub use context::{credential_validation, evidence, evidence_result};
pub use identity::{actor_attribution_inputs, ordinary, ordinary_result, ordinary_subject_spec, ActorKind, Delegation};
pub use interaction::*;
pub use recipients::*;
pub use share::{
    grant, interaction_grant_projection, interaction_person_projection, person_id,
    resource_share_validation, safe_interaction_result, share_grant,
    project_interaction_grant,
};
pub use share_links::recipient_input_selection::*;
pub use share_links::{
    audience_facts, audience_facts_projection, collect_id_facts, id_facts, id_projection,
    incoming_recipient, projected_ids, share_audience_valid, share_link_valid, subject_allowed,
};

pub use crate::text::{
    byte_len, contains_control, has_non_whitespace, nonblank, trimmed, trimmed_byte_len,
    trimmed_length,
};
