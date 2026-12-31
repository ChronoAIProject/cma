use crate::decisions::safe_component_name;
use crate::enforcement::same_bytes;
use vstd::prelude::*;

verus! {
    pub open spec fn historical_removal_rule(stored: HistoricalRemoval, expected: (&[u8], &[u8], &[u8]), result: bool) -> bool {
        result <==> stored.status == JournalStatus::Completed
            && same_bytes(stored.kind@, b"remove"@)
            && same_bytes(stored.operation@, expected.0@)
            && same_bytes(stored.workspace@, expected.1@)
            && same_bytes(stored.sandbox@, expected.2@)
    }

    pub open spec fn indexed_trash_source_rule(action: Seq<u8>, outcome: Option<&str>, scope: Option<&str>, code: Option<&str>, result: IndexedTrashSource) -> bool {
        let removal = same_bytes(action, b"remove_workspace"@)
            && retained_workspace_marker_rule(outcome, "completed"@, true) && retained_workspace_marker_rule(scope, "workspace"@, true);
        let discard = same_bytes(action, b"initialize_workspace"@)
            && retained_workspace_marker_rule(outcome, "failed"@, true) && retained_workspace_marker_rule(scope, "workspace"@, true)
            && retained_workspace_marker_rule(code, "workspace_initialize_discarded"@, true);
        let purge = same_bytes(action, b"purge_agent_slot"@)
            && retained_workspace_marker_rule(outcome, "completed"@, true) && retained_workspace_marker_rule(scope, "agent_slot"@, true);
        &&& (result == IndexedTrashSource::RemovedWorkspace <==> removal)
        &&& (result == IndexedTrashSource::DiscardedInitialization <==> discard)
        &&& (result == IndexedTrashSource::PurgedAgentSlot <==> purge)
        &&& (result == IndexedTrashSource::Unqualified <==> !removal && !discard && !purge)
    }

    pub open spec fn retained_workspace_marker_rule(observed: Option<&str>, workspace: Seq<char>, result: bool) -> bool {
        result <==> observed.is_some() && observed.unwrap()@ == workspace
    }

    pub open spec fn indexed_workspace_removal_rule(receipt: (&[u8], &str), operation: Seq<u8>, scope: Option<&str>, observed: Option<&str>, result: bool) -> bool {
        result <==> same_bytes(receipt.0@, operation)
            && scope.is_some() && scope.unwrap()@ == receipt.1@
            && observed.is_some() && observed.unwrap()@ == receipt.1@
    }

    pub open spec fn indexed_workspace_discard_rule(scope: Option<&str>, observed: Option<&str>, result: bool) -> bool {
        result <==> scope.is_some() && observed.is_some() && scope.unwrap()@ == observed.unwrap()@
    }

    pub open spec fn indexed_slot_purge_rule(receipt: (&[u8], &str), operation: Seq<u8>, scope: Option<&str>, result: bool) -> bool {
        result <==> same_bytes(receipt.0@, operation)
            && scope.is_some() && scope.unwrap()@ == receipt.1@
    }

    pub open spec fn retained_workspace_publication_rule(action: Seq<u8>, outcome: Option<&str>, result: WorkspacePublication) -> bool {
        let completed = retained_workspace_marker_rule(outcome, "completed"@, true);
        let bootstrap = same_bytes(action, b"bootstrap"@);
        let initialize = same_bytes(action, b"initialize_workspace"@);
        &&& (result == WorkspacePublication::Bootstrap <==> completed && bootstrap)
        &&& (result == WorkspacePublication::Initialize <==> completed && initialize)
        &&& (result == WorkspacePublication::Ignore <==> !completed || (!bootstrap && !initialize))
    }

    pub open spec fn retained_workspace_path_candidate_rule(stored: Seq<u8>, workspace: Seq<u8>, name: &[u8], result: bool) -> bool {
        result <==> same_bytes(stored, workspace) && safe_component_name(name, true)
    }

    pub open spec fn retained_source_digest_rule(computed: Seq<u8>, stored: Seq<u8>, result: bool) -> bool {
        result <==> same_bytes(computed, stored)
    }
}
