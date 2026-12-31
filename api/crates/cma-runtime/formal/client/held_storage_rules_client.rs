use cma_runtime::held_storage_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_same_file() {
        let same = same_held_file((3, 9), (3, 9));
        assert(same); // checks same_file_rule as held-storage-identity with held_storage_rules_client::check_same_file in held_storage_rules::held_metadata_contract
        let changed_device = same_held_file((3, 9), (4, 9));
        let changed_inode = same_held_file((3, 9), (3, 10));
        assert(!changed_device && !changed_inode);
    }
}
