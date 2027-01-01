use cma_core_store::sandbox_storage::unpublished_recovery_admission::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_recovery_evidence() {
    let whole = recovery_evidence(Some(3u8), Some(true), Some(8u64));
    let runtime = recovery_evidence(None::<u8>, Some(true), Some(8u64));
    let claim = recovery_evidence(Some(3u8), None::<bool>, Some(8u64));
    let generation = recovery_evidence(Some(3u8), Some(true), None);
    assert(whole == Some(RecoveryEvidence { runtime: 3u8, claim: true, generation: 8u64 }) && runtime is None && claim is None && generation is None); // checks recovery_evidence_rule with unpublished_recovery_admission_client::check_recovery_evidence in unpublished_recovery_admission::a_recovery_needs_every_piece_of_evidence
}

pub fn check_recovery_parent(id: &str, status: &str) {
    let parent = recovery_parent(id, status, 5u8, 7, 0, 900);
    assert(parent.id@ == id@ && parent.status@ == status@ && parent.predecessor == 5 && parent.revision == 7 && parent.last_seq == 0 && parent.before_ms == 900); // checks recovery_parent_rule with unpublished_recovery_admission_client::check_recovery_parent in unpublished_recovery_admission::the_admission_write_names_the_exact_parent
}

pub fn only_a_shard_owner_permits_the_recovery_clock() {
    let owned = recovery_clock_source(17u16, Some(3u8));
    let missing = recovery_clock_source(17u16, None::<u8>);
    assert(owned == Some((17u16, 3u8)) && missing is None); // checks recovery_clock_source_rule with unpublished_recovery_admission_client::only_a_shard_owner_permits_the_recovery_clock in unpublished_recovery_admission::only_a_shard_owner_permits_the_recovery_clock
}

}
