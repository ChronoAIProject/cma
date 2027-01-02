use cma_core_store::delete_publication::offline_path::offline_delete_slot;
use cma_core_store::delete_publication::offline_path::{offline_delete_paths, OfflineDeletePaths};
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;

verus! {
    fn admits_only_original_single_components() {
        let good_bytes = [b'a'; 5];
        let empty_bytes: [u8; 0] = [];
        let slash_bytes = [b'a', b'g', b't', b'/', b'a'];
        let current_bytes = [b'.'];
        let parent_bytes = [b'.'; 2];
        let dots_bytes = [b'.'; 3];
        proof! {
            assert forall |i: int| 0 <= i < 5 implies #[trigger] good_bytes@[i] != b'/' by {};
            assert(slash_bytes@[3] == b'/');
            assert(current_bytes@[0] == b'.');
            assert(parent_bytes@[0] == b'.' && parent_bytes@[1] == b'.');
            assert forall |i: int| 0 <= i < 3 implies #[trigger] dots_bytes@[i] != b'/' by {};
        }
        let safe = offline_delete_slot(&good_bytes);
        let empty = offline_delete_slot(&empty_bytes);
        let slash = offline_delete_slot(&slash_bytes);
        let current = offline_delete_slot(&current_bytes);
        let parent = offline_delete_slot(&parent_bytes);
        let dots = offline_delete_slot(&dots_bytes);
        assert(safe && !empty && !slash && !current && !parent && dots); // checks offline_delete_slot_rule with delete_offline_path_client::admits_only_original_single_components in delete_offline_path::offline_delete_rejects_non_component_slots
    }

    fn offline_companion_paths(path: &str) {
        let slot = [b'a'];
        let invalid_slot = [b'/'];
        let key = [b'a'; 64];
        proof! {
            reveal_strlit("original path");
            reveal_strlit("other path");
            assert(slot@[0] != b'.' && slot@[0] != b'/');
            assert(invalid_slot@[0] == b'/');
            assert forall |i: int| 0 <= i < 64 implies #[trigger] key@[i] == b'a' by {};
        }
        let rejected = offline_delete_paths(&invalid_slot, WorktreeStatus::Removed, Some((&key, 29u64)), path, path);
        let removed = offline_delete_paths(&slot, WorktreeStatus::Removed, Some((&slot, 29u64)), path, path);
        let removed_keyless = offline_delete_paths::<u64>(&slot, WorktreeStatus::Removed, None, path, path);
        let invalid_key = offline_delete_paths(&slot, WorktreeStatus::Ready, Some((&slot, 29u64)), path, path);
        let wrong_path = offline_delete_paths(&slot, WorktreeStatus::Ready, Some((&key, 29u64)), "other path", "original path");
        let ready = offline_delete_paths::<u64>(&slot, WorktreeStatus::Ready, None, path, path);
        let preparing = offline_delete_paths::<u64>(&slot, WorktreeStatus::Creating, None, path, path);
        let both = offline_delete_paths(&slot, WorktreeStatus::Ready, Some((&key, 29u64)), path, path);
        assert(wrong_path is InvalidWorktreeIdentity && (removed_keyless matches OfflineDeletePaths::CheckRemovedCheckout(carried) && carried is None));
        assert(rejected is InvalidAgentSlot && (removed matches OfflineDeletePaths::CheckRemovedCheckout(carried) && carried == Some(29)) && invalid_key is InvalidWorktreeIdentity && ready is MissingReadyWorktree && preparing is AgentHome && (both matches OfflineDeletePaths::AgentHomeAndWorktree { key, path: kept } && key == 29 && kept@ == path@)); // checks offline_delete_paths_result with delete_offline_path_client::offline_companion_paths in delete_offline_path::offline_companions_preserve_original_checkout_and_refusal_order
    }
}
