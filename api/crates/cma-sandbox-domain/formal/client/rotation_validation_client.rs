use cma_sandbox_domain::rotation_records::{
    rotation_header_valid, rotation_participant_prefix, rotation_participant_valid,
    rotation_roster_valid, SandboxRotationAgentIdentity,
};
use vstd::prelude::*;

verus! {

pub fn check_rotation_header(sandbox: &str, owner: &str, profile: &str, digest: &str) {
    let missing_revision = rotation_header_valid(sandbox, owner, profile, 0, digest);
    assert(!missing_revision); // checks rotation_header_rule with rotation_validation_client::check_rotation_header in rotation_validation::rotation_rejects_wrong_identity_and_duplicate_participants
}

pub fn check_rotation_participant(agent: &SandboxRotationAgentIdentity)
    requires vstd::utf8::encode_utf8(agent.conversation_id@).len() > 512,
{
    let invalid = rotation_participant_valid(agent);
    assert(!invalid); // checks rotation_participant_rule with rotation_validation_client::check_rotation_participant in rotation_validation::rotation_rejects_wrong_identity_and_duplicate_participants
}

pub fn check_rotation_prefix(
    rows: &[SandboxRotationAgentIdentity], candidate: &SandboxRotationAgentIdentity,
)
    requires rows@.len() == 1, rows[0].conversation_id@ == candidate.conversation_id@,
{
    let duplicate = rotation_participant_prefix(rows, candidate);
    assert(!duplicate); // checks rotation_participant_prefix_rule with rotation_validation_client::check_rotation_prefix in rotation_validation::rotation_rejects_wrong_identity_and_duplicate_participants
}

pub fn check_rotation_roster(rows: &[SandboxRotationAgentIdentity])
    requires rows@.len() == 2, rows[0].agent_id.0@ == rows[1].agent_id.0@,
{
    let duplicate = rotation_roster_valid(rows);
    assert(!duplicate) by { // checks rotation_roster_rule with rotation_validation_client::check_rotation_roster in rotation_validation::rotation_rejects_wrong_identity_and_duplicate_participants
        assert(!cma_sandbox_domain::rotation_records::rotation_roster_row_valid(rows@, 1));
    };
}

}
