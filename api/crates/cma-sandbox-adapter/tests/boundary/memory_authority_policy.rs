#[test]
fn memory_mutation_fence_and_origin_horizon() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_mutation_fence_valid, memory_origin_after_horizon,
    };
    assert!(memory_mutation_fence_valid(3, 3));
    assert!(!memory_mutation_fence_valid(0, 3));
    assert!(!memory_mutation_fence_valid(4, 3));
    assert!(memory_origin_after_horizon(3, None));
    assert!(memory_origin_after_horizon(4, Some(3)));
    assert!(!memory_origin_after_horizon(3, Some(3)));
}

#[test]
fn memory_replay_parent_and_receiver() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_replay_parent_current, memory_same_receiver, memory_successor_receiver, MemoryReceiver,
    };
    assert!(memory_replay_parent_current(false, "install_skill", 1, 1, 2, 3, false));
    assert!(!memory_replay_parent_current(false, "install_skill", 1, 2, 2, 3, false));
    assert!(!memory_replay_parent_current(true, "remove_workspace", 1, 1, 3, 3, false));
    let prior = MemoryReceiver { sandbox: "s", generation: 3, home: "h", boot: "a" };
    let next = MemoryReceiver { boot: "b", ..prior };
    assert!(memory_same_receiver(None, None));
    assert!(memory_same_receiver(Some(prior), Some(prior)));
    assert!(!memory_same_receiver(Some(prior), Some(next)));
    assert!(memory_successor_receiver(true, "bootstrap", 2, 1, Some(prior), Some(next)));
    assert!(!memory_successor_receiver(true, "bootstrap", 1, 1, Some(prior), Some(next)));
    assert!(!memory_successor_receiver(true, "stop_agent", 2, 1, Some(prior), Some(next)));
}

#[test]
fn prepared_slot_authority_preserves_all_fences_and_refusal_priority() {
    use cma_sandbox_adapter::memory_authority_policy::{
        prepared_slot_authority_refusal, PreparedSlotAuthorityRefusal,
    };
    use PreparedSlotAuthorityRefusal::{InvalidFence, StaleFence, WorkspaceSuperseded};

    assert_eq!(prepared_slot_authority_refusal(5, 5, 5, 5, false), None);
    assert_eq!(prepared_slot_authority_refusal(1, 0, 0, 0, false), None);
    assert_eq!(prepared_slot_authority_refusal(0, 5, 5, 5, true), Some(InvalidFence));
    for (runtime, workspace, slot) in [(6, 5, 5), (5, 6, 5), (5, 5, 6)] {
        assert_eq!(
            prepared_slot_authority_refusal(5, runtime, workspace, slot, true),
            Some(StaleFence),
        );
    }
    assert_eq!(prepared_slot_authority_refusal(5, 5, 5, 5, true), Some(WorkspaceSuperseded));
}

#[test]
fn prepared_slot_receipt_requires_exact_latest_open() {
    use cma_sandbox_adapter::memory_authority_policy::{
        prepared_slot_receipt_matches, MemoryReceiver, PreparedSlotOpen,
    };
    let receiver = MemoryReceiver { sandbox: "s", generation: 1, home: "h", boot: "b" };
    let receipt = PreparedSlotOpen {
        workspace: "w",
        slot: "a",
        retained_binding: Some(("w", "a")),
        action: "open_agent_complete",
        retained_barrier: 2,
        current_barrier: 2,
        retained_receiver: Some(receiver),
        receiver,
        succeeded: true,
        latest_operation: Some("id"),
        operation: "id",
    };
    assert!(prepared_slot_receipt_matches(receipt));
    for changed in [
        PreparedSlotOpen { retained_binding: Some(("other", "a")), ..receipt },
        PreparedSlotOpen { retained_binding: Some(("w", "other")), ..receipt },
        PreparedSlotOpen { retained_binding: None, ..receipt },
        PreparedSlotOpen { action: "stop_agent", ..receipt },
        PreparedSlotOpen { retained_barrier: 1, ..receipt },
        PreparedSlotOpen { retained_receiver: None, ..receipt },
        PreparedSlotOpen { receiver: MemoryReceiver { boot: "stale", ..receiver }, ..receipt },
        PreparedSlotOpen { succeeded: false, ..receipt },
        PreparedSlotOpen { latest_operation: None, ..receipt },
        PreparedSlotOpen { latest_operation: Some("older"), ..receipt },
    ] {
        assert!(!prepared_slot_receipt_matches(changed));
    }
}

#[test]
fn memory_replay_key_requires_exact_scope_origin_action_and_payload() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_cached_replay_key_matches, MemoryMutationKey, MemoryMutationScope,
    };
    let retained = MemoryMutationKey {
        scope: MemoryMutationScope::Agent("workspace", "agent"),
        action: "open_agent_complete",
        originating_fence: 7,
        fingerprint: "fingerprint",
    };
    assert!(memory_cached_replay_key_matches(retained, retained));
    for incoming in [
        MemoryMutationKey { scope: MemoryMutationScope::Credential, ..retained },
        MemoryMutationKey { scope: MemoryMutationScope::Runtime, ..retained },
        MemoryMutationKey { scope: MemoryMutationScope::Workspace("workspace"), ..retained },
        MemoryMutationKey { scope: MemoryMutationScope::Agent("other", "agent"), ..retained },
        MemoryMutationKey { scope: MemoryMutationScope::Agent("workspace", "other"), ..retained },
        MemoryMutationKey { action: "stop_agent", ..retained },
        MemoryMutationKey { originating_fence: 8, ..retained },
        MemoryMutationKey { fingerprint: "another-payload", ..retained },
    ] {
        assert!(!memory_cached_replay_key_matches(retained, incoming));
    }
}

#[test]
fn memory_scope_fence_precedes_both_parent_refusals() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_mutation_preflight_refusal, MemoryMutationPreflightRefusal,
    };
    use MemoryMutationPreflightRefusal::{StaleFence, Superseded};

    assert_eq!(memory_mutation_preflight_refusal(4, 4, false, false), None);
    assert_eq!(memory_mutation_preflight_refusal(3, 4, true, true), Some(StaleFence(4)));
    assert_eq!(memory_mutation_preflight_refusal(4, 4, true, false), Some(Superseded));
    assert_eq!(memory_mutation_preflight_refusal(4, 4, false, true), Some(Superseded));
}

#[test]
fn memory_parent_custody_uses_all_observed_workspace_ids() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_action_binds_receiver, memory_target_superseded, MemoryMutationScope,
    };
    let agent = MemoryMutationScope::Agent("w", "a");
    let workspace = MemoryMutationScope::Workspace("w");
    assert!(!memory_target_superseded(agent, "open_agent_complete", false, Some("w"), None, Some("w")));
    for (bound, purged, planned) in [
        (Some("other"), None, None),
        (None, Some("other"), None),
        (None, None, Some("other")),
    ] {
        assert!(memory_target_superseded(agent, "stop_agent", false, bound, purged, planned));
    }
    assert!(!memory_target_superseded(agent, "purge_agent_slot", false, None, Some("w"), None));
    assert!(!memory_target_superseded(agent, "stop_agent", false, None, Some("w"), None));
    assert!(memory_target_superseded(agent, "restart_agent", false, None, Some("w"), None));
    assert!(memory_target_superseded(agent, "stop_agent", true, None, Some("w"), None));
    assert!(!memory_target_superseded(workspace, "remove_workspace", true, None, None, None));
    assert!(memory_target_superseded(workspace, "initialize_workspace", true, None, None, None));
    for action in [
        "bootstrap", "restore_and_reopen_batch", "prepare_agent_resources",
        "restart_agent", "open_agent_complete", "stop_agent", "rotate_credential",
    ] {
        assert!(memory_action_binds_receiver(action));
    }
    assert!(!memory_action_binds_receiver("purge_agent_slot"));
    assert!(!memory_action_binds_receiver("bootstrap_prepared_runtime"));
}

#[test]
fn memory_mutation_followup_separates_effect_replay_and_refusal() {
    use cma_sandbox_adapter::memory_authority_policy::{
        memory_mutation_followup, MemoryMutationFollowup::*,
    };
    let reopen = "restore_and_reopen_batch";
    assert_eq!(memory_mutation_followup(reopen, true, true), AppliedReopen);
    assert_eq!(memory_mutation_followup("bootstrap", true, true), AppliedOther);
    assert_eq!(memory_mutation_followup(reopen, true, false), Ignore);
    for action in [reopen, "open_agent_complete", "prepare_agent_resources", "restart_agent"] {
        assert_eq!(memory_mutation_followup(action, false, true), AgentReplay);
        assert_eq!(memory_mutation_followup(action, false, false), Ignore);
    }
    assert_eq!(memory_mutation_followup("stop_agent", false, true), Ignore);
}

#[test]
fn memory_replayed_agent_fence_requires_both_live_identities() {
    use cma_sandbox_adapter::memory_authority_policy::memory_replayed_agent_fence;

    assert_eq!(
        memory_replayed_agent_fence(true, "boot", "boot", "open", "open", 3, 5),
        Some(5)
    );
    assert_eq!(
        memory_replayed_agent_fence(true, "boot", "boot", "open", "open", 7, 5),
        Some(7)
    );
    assert_eq!(
        memory_replayed_agent_fence(true, "old", "boot", "open", "open", 3, 5),
        None
    );
    assert_eq!(
        memory_replayed_agent_fence(true, "boot", "boot", "other", "open", 3, 5),
        None
    );
    assert_eq!(
        memory_replayed_agent_fence(false, "boot", "boot", "open", "open", 3, 5),
        None
    );
}

#[test]
fn memory_workspace_effect_controls_the_descendant_barrier() {
    use cma_sandbox_adapter::memory_authority_policy::memory_workspace_descendant_access;

    assert_eq!(memory_workspace_descendant_access("remove_workspace", None), Some(false));
    assert_eq!(memory_workspace_descendant_access("remove_workspace", Some(false)), None);
    assert_eq!(memory_workspace_descendant_access("initialize_workspace", None), None);
    assert_eq!(memory_workspace_descendant_access("initialize_workspace", Some(false)), None);
    assert_eq!(memory_workspace_descendant_access("initialize_workspace", Some(true)), Some(true));
    assert_eq!(memory_workspace_descendant_access("restart_agent", Some(true)), None);
}

#[test]
fn memory_mutation_receipt_cache_keeps_exactly_256_completions() {
    use cma_sandbox_adapter::memory_authority_policy::memory_mutation_receipt_limit_exceeded;

    assert!(!memory_mutation_receipt_limit_exceeded(0));
    assert!(!memory_mutation_receipt_limit_exceeded(256));
    assert!(memory_mutation_receipt_limit_exceeded(257));
    assert!(memory_mutation_receipt_limit_exceeded(usize::MAX));
}

#[test]
fn memory_identity_guards_preserve_original_fields() {
    use cma_sandbox_adapter::memory_authority_policy::{memory_safe_name, memory_safe_identity, memory_owner_slot, memory_status_identity};
    for bad in [b"".as_slice(), b".", b"..", b"a/b", b"a\0", "é".as_bytes()] {
        assert!(!memory_safe_name(bad));
        assert!(!memory_safe_identity(bad));
    }
    assert!(memory_safe_name(b".hidden"));
    assert!(!memory_safe_identity(b".hidden"));
    assert!(memory_safe_identity(&[b'a'; 64]));
    assert!(!memory_safe_identity(&[b'a'; 65]));
    assert!(memory_owner_slot(Some("agent-1"), Some("agent-1")));
    assert!(!memory_owner_slot(Some("agent-1"), Some("agent-2")));
    assert!(!memory_owner_slot(None, None));
    assert!(memory_status_identity("s", 1, "h", "s", 1, "h"));
    assert!(!memory_status_identity("s", 1, "h", "other", 1, "h"));
    assert!(!memory_status_identity("s", 1, "h", "s", 2, "h"));
    assert!(!memory_status_identity("s", 1, "h", "s", 1, "other"));
}

#[test]
fn memory_purge_refuses_foreign_or_occupied_worktree() {
    use cma_sandbox_adapter::memory_authority_policy::{memory_purge_admission, MemoryPurgeAdmission::*, MemoryPurgeBinding::*};
    let target = Some(("workspace", "worktree"));
    assert_eq!(memory_purge_admission(".", target, NotObserved, None), InvalidSlot);
    assert_eq!(memory_purge_admission("agent", Some(("workspace", ".")), NotObserved, None), InvalidWorktree);
    assert_eq!(memory_purge_admission("agent", None, NotObserved, None), Purge);
    assert_eq!(memory_purge_admission("agent", target, NotObserved, None), ReadBinding);
    assert_eq!(memory_purge_admission("agent", target, Found("other", "worktree"), None), Conflict);
    assert_eq!(memory_purge_admission("agent", target, Found("workspace", "other"), None), Conflict);
    assert_eq!(memory_purge_admission("agent", target, Found("workspace", "worktree"), Some(true)), Purge);
    assert_eq!(memory_purge_admission("agent", target, Missing, None), ReadTarget);
    assert_eq!(memory_purge_admission("agent", target, Missing, Some(true)), Conflict);
    assert_eq!(memory_purge_admission("agent", target, Missing, Some(false)), Purge);
}

#[test]
fn workspace_removal_preserves_named_lineage() {
    use cma_sandbox_adapter::memory_authority_policy::{workspace_removal_lineage_matches, workspace_removal_route, WorkspaceRemovalObservation::*, WorkspaceRemovalRoute::*};
    assert_eq!(workspace_removal_route("id", ".", Unobserved), InvalidIdentity);
    assert_eq!(workspace_removal_route("id", "name", Unobserved), ReadName);
    assert_eq!(workspace_removal_route("id", "name", Named("id")), Continue);
    assert_eq!(workspace_removal_route("id", "name", Named("foreign")), ForeignLineage);
    assert_eq!(workspace_removal_route("id", "name", OtherNamesUnobserved), ReadOtherNames);
    assert_eq!(workspace_removal_route("id", "name", OtherName(Some("id"))), ForeignName);
    assert_eq!(workspace_removal_route("id", "name", OtherName(None)), Continue);
    assert!(workspace_removal_lineage_matches("id", "id"));
    assert!(!workspace_removal_lineage_matches("id", "other"));
}

#[test]
fn workspace_child_rows_require_exact_removal_lineage() {
    use cma_sandbox_adapter::memory_authority_policy::{workspace_removal_binding_matches, workspace_removal_purged_matches};
    assert!(workspace_removal_binding_matches("target", "target", true));
    assert!(workspace_removal_binding_matches("target", "other", false));
    assert!(!workspace_removal_binding_matches("target", "target", false));
    assert!(!workspace_removal_binding_matches("target", "other", true));
    assert!(workspace_removal_purged_matches("target", Some("target")));
    assert!(!workspace_removal_purged_matches("target", Some("other")));
    assert!(!workspace_removal_purged_matches("target", None));
}

#[test]
fn memory_attachment_correlates_exact_receipt_fields() {
    use cma_sandbox_adapter::memory_authority_policy::{memory_attachment_live, memory_attachment_scope_matches, memory_attachment_stale_fence, memory_attachment_worktree, MemoryAttachmentScope};
    let retained = MemoryAttachmentScope { runtime: "runtime", slot: "slot", fence: 9, boot: "boot", operation: "op", conversation: "session", stream: 17u128 };
    let expected = MemoryAttachmentScope { runtime: "runtime", slot: "slot", fence: 9, boot: "boot", operation: "op", conversation: "session", stream: Some(17u128) };
    assert!(memory_attachment_scope_matches(expected, retained));
    assert!(memory_attachment_scope_matches(MemoryAttachmentScope { stream: None, ..expected }, retained));
    for changed in [
        MemoryAttachmentScope { runtime: "other", ..expected }, MemoryAttachmentScope { slot: "other", ..expected },
        MemoryAttachmentScope { fence: 8, ..expected }, MemoryAttachmentScope { boot: "other", ..expected },
        MemoryAttachmentScope { operation: "other", ..expected }, MemoryAttachmentScope { conversation: "other", ..expected },
        MemoryAttachmentScope { stream: Some(18), ..expected },
    ] {
        assert!(!memory_attachment_scope_matches(changed, retained));
    }
    assert!(memory_attachment_live(true, "boot", "boot", "session", "session"));
    assert!(!memory_attachment_live(true, "old", "boot", "session", "session"));
    assert!(!memory_attachment_live(true, "boot", "boot", "session", "other"));
    assert!(!memory_attachment_live(false, "boot", "boot", "session", "session"));
    assert_eq!(memory_attachment_stale_fence(8, 9, 2), Some(9));
    assert_eq!(memory_attachment_stale_fence(8, 2, 10), Some(10));
    assert_eq!(memory_attachment_stale_fence(10, 2, 10), None);
    assert!(memory_attachment_worktree("slot", "slot", "path", "path"));
    assert!(!memory_attachment_worktree("slot", "other", "path", "path"));
    assert!(!memory_attachment_worktree("slot", "slot", "path", "other"));
}

#[test]
fn workspace_scope_and_prepared_receipt_preserve_first_refusal() {
    use cma_sandbox_adapter::memory_authority_policy::*;
    assert_eq!(memory_workspace_scope(None), None);
    assert_eq!(memory_workspace_scope(Some(".")), None);
    assert_eq!(memory_workspace_scope(Some("valid-workspace")), Some("valid-workspace"));
    assert_eq!(prepared_slot_verification(0, 2, 3, 4, true, || panic!("invalid fence cannot inspect receipt")),
        PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::InvalidFence));
    assert_eq!(prepared_slot_verification(3, 2, 3, 4, true, || panic!("stale fence cannot inspect receipt")),
        PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::StaleFence));
    assert_eq!(prepared_slot_verification(4, 2, 3, 4, true, || panic!("superseded workspace cannot inspect receipt")),
        PreparedSlotVerification::Fence(PreparedSlotAuthorityRefusal::WorkspaceSuperseded));
    assert_eq!(prepared_slot_verification(4, 2, 3, 4, false, || None), PreparedSlotVerification::MissingReceipt);
}

#[test]
fn retained_home_uses_exact_owner_and_nondecreasing_generation() {
    use cma_sandbox_adapter::memory_authority_policy::{memory_home_authority_allows, memory_home_identity};
    assert_eq!(memory_home_identity(None), None);
    assert_eq!(memory_home_identity(Some("")), None);
    assert_eq!(memory_home_identity(Some(" retained ")), Some(" retained "));
    assert!(memory_home_authority_allows("owner", "owner", 7, 7));
    assert!(memory_home_authority_allows("owner", "owner", 7, 8));
    assert!(!memory_home_authority_allows("owner", "owner", 7, 6));
    assert!(!memory_home_authority_allows("owner", "other", 7, 8));
}

#[test]
fn credential_admission_and_command_bounds_keep_original_order() {
    use cma_sandbox_adapter::memory_authority_policy::*;
    assert!(memory_command_bounds_valid(1, 1800, 1));
    assert!(!memory_command_bounds_valid(2, 1, 1));
    assert!(!memory_command_bounds_valid(600, 1801, 1));
    assert!(!memory_command_bounds_valid(600, 1800, 0));
    assert_eq!(memory_credential_plan_admission(b"", Some(1), true), MemoryCredentialPlanAdmission::Invalid);
    assert_eq!(memory_credential_plan_admission(b"bad\r", Some(1), true), MemoryCredentialPlanAdmission::Invalid);
    assert_eq!(memory_credential_plan_admission(b"good", Some(0), true), MemoryCredentialPlanAdmission::Invalid);
    assert_eq!(memory_credential_plan_admission(b"good", Some(1), true), MemoryCredentialPlanAdmission::UnsupportedRoute);
    assert_eq!(memory_credential_plan_admission(b"good", None, false), MemoryCredentialPlanAdmission::Accepted);
    assert_eq!(memory_credential_replacement(Some(7), Some(6), || panic!("backwards generation must not observe credential equality")), MemoryCredentialReplacement::Backwards);
    assert_eq!(memory_credential_replacement(Some(7), Some(7), || false), MemoryCredentialReplacement::Reused);
    assert_eq!(memory_credential_replacement(Some(7), Some(7), || true), MemoryCredentialReplacement::Accepted);
    assert_eq!(memory_credential_replacement(Some(7), None, || panic!("missing generation must not observe credential equality")), MemoryCredentialReplacement::MissingGeneration);
}
