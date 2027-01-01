use cma_core_store::delete_publication::offline_path::offline_delete_slot;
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
}
