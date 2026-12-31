use cma_core_store::agent_log_segments::reads::metadata::creation::{
    creation_matches, lookup_coordinates, CreationIdentity,
};
use vstd::prelude::*;

verus! {

fn creation_lookup_uses_the_original_agent_and_sequence_one() {
    let requested = lookup_coordinates("agent");
    assert(requested.0@ == "agent"@ && requested.1 == 1); // checks creation_metadata_lookup_rule with creation_lookup_uses_the_original_agent_and_sequence_one in agent_log_creation_metadata::creation_read_records_size_after_validating_the_exact_row
}

fn original_creation_identity() -> (identity: CreationIdentity<'static>)
    ensures identity.agent@ == "agent"@, identity.workspace@ == "workspace"@,
        identity.worktree@ == "original"@,
{
    CreationIdentity { agent: "agent", workspace: "workspace", worktree: "original" }
}

fn creation_metadata_requires_the_first_event_and_original_location() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("foreign");
        reveal_strlit("workspace");
        reveal_strlit("other");
        reveal_strlit("original");
        reveal_strlit("replacement");
    }
    let exact = creation_matches(original_creation_identity(), "agent", 1, Some(("workspace", "original")));
    let wrong_agent = creation_matches(original_creation_identity(), "foreign", 1, Some(("workspace", "original")));
    let wrong_sequence = creation_matches(original_creation_identity(), "agent", 2, Some(("workspace", "original")));
    let wrong_workspace = creation_matches(original_creation_identity(), "agent", 1, Some(("other", "original")));
    let wrong_worktree = creation_matches(original_creation_identity(), "agent", 1, Some(("workspace", "replacement")));
    let absent = creation_matches(original_creation_identity(), "agent", 1, None);
    assert(exact && !wrong_agent && !wrong_sequence && !wrong_workspace && !wrong_worktree && !absent); // checks creation_metadata_identity_rule with creation_metadata_requires_the_first_event_and_original_location in agent_log_creation_metadata::creation_metadata_returns_exact_bson_size_only_for_the_original_source
}

}
