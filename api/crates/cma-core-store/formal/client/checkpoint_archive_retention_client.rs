use cma_core_store::checkpoint_objects::retention_rules::*;
use vstd::prelude::*;

verus! {

fn check_checkpoint_archive_scope() {
    proof {
        reveal_strlit("sbx_one");
        reveal_strlit("sbx_two");
        reveal_strlit("home-a");
        reveal_strlit("home-b");
        assert("sbx_one"@[4] != "sbx_two"@[4]);
        assert("home-a"@[5] != "home-b"@[5]);
    }
    let own = checkpoint_archive_scope_matches("sbx_one", "home-a", "sbx_one", "home-a");
    let sandbox = checkpoint_archive_scope_matches("sbx_two", "home-a", "sbx_one", "home-a");
    let reference = checkpoint_archive_scope_matches("sbx_one", "home-b", "sbx_one", "home-a");
    assert(own && !sandbox && !reference); // checks checkpoint_archive_scope_rule with check_checkpoint_archive_scope in checkpoint_archive_retention::archive_belongs_to_one_sandbox_and_reference
}

fn check_checkpoint_archive_eviction(id: &str, sandbox: &str, reference: &str, sha256: &str, other: &str)
    requires
        other@ != sha256@,
{
    let absent = checkpoint_archive_eviction(None, sandbox, reference, sha256);
    let own = checkpoint_archive_eviction(
        Some(CheckpointArchiveEvidence { id, sandbox_id: sandbox, object_reference: reference, sha256 }),
        sandbox, reference, sha256,
    );
    let foreign = checkpoint_archive_eviction(
        Some(CheckpointArchiveEvidence { id, sandbox_id: sandbox, object_reference: reference, sha256: other }),
        sandbox, reference, sha256,
    );
    assert((absent matches CheckpointArchiveEviction::Absent) && (foreign matches CheckpointArchiveEviction::Foreign) && (own matches CheckpointArchiveEviction::Retire(change) && change.id@ == id@ && change.from@ == "published"@ && change.to@ == "deleting"@)); // checks checkpoint_archive_eviction_rule with check_checkpoint_archive_eviction in checkpoint_archive_retention::only_the_exact_evicted_archive_is_retired
}

fn check_checkpoint_archive_retired() {
    let one = checkpoint_archive_retired(1);
    let none = checkpoint_archive_retired(0);
    let two = checkpoint_archive_retired(2);
    assert(one && !none && !two); // checks checkpoint_archive_retired_rule with check_checkpoint_archive_retired in checkpoint_archive_retention::retirement_changes_exactly_one_manifest
}

}
