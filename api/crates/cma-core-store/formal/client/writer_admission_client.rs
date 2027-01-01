use cma_core_store::agent_log_segments::writer_admission::rules::*;
use cma_core_store::agent_log_storage::publication_admission::rules::{AdmissionKind, GateName, GateProof};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn entry_namespace_keeps_gate_order(worker_key: &str)
    requires
        worker_key.spec_bytes() == seq![112u8, 101u8, 110u8, 100u8, 105u8, 110u8, 103u8, 45u8, 119u8, 111u8, 114u8, 107u8, 101u8, 114u8, 58u8, 118u8, 49u8, 58u8],
{
    proof {
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
    }
    let ordinary = admission_plan("a", AdmissionEntry::Ordinary(AdmissionKind::Rollover));
    let recovery = admission_plan("a", AdmissionEntry::Ordinary(AdmissionKind::CapacityRecovery));
    let worker = admission_plan(worker_key, AdmissionEntry::PendingWorker);
    let invalid = admission_plan(worker_key, AdmissionEntry::Ordinary(AdmissionKind::Activation));
    let invalid_worker = admission_plan("a", AdmissionEntry::PendingWorker);
    assert((ordinary matches Some(p) && p.kind is Rollover && p.writer is Segments && p.recovery is Skip && p.permit_existing && p.format == 1) && (recovery matches Some(p) && p.recovery == RecoveryFence::FenceAndStore(GateName::CapacityRecovery)) && (worker matches Some(p) && p.kind is Activation && p.writer is Segments && p.recovery == RecoveryFence::FenceOnly(GateName::CapacityRecovery) && !p.permit_existing) && invalid is None && invalid_worker is None); // checks writer_admission_plan_rule with writer_admission_client::entry_namespace_keeps_gate_order in agent_log_strand_c::writer_admission_keeps_namespace_and_fences
}

pub fn lookup_carries_exact_identity(id: &str) {
    let plan = admission_lookup(id);
    assert(plan.collection@ == "agent_log_admissions"@ && plan.id_field@ == "_id"@ && plan.id@ == id@ && !plan.snapshot); // checks writer_admission_lookup_rule with writer_admission_client::lookup_carries_exact_identity in agent_log_strand_c::writer_admission_keeps_namespace_and_fences
}

pub fn pending_worker_requires_fresh_receipt() {
    let worker = AdmissionPlan { kind: AdmissionKind::Activation, writer: GateName::Segments, recovery: RecoveryFence::FenceOnly(GateName::CapacityRecovery), permit_existing: false, format: 1 };
    let ordinary = AdmissionPlan { kind: AdmissionKind::CapacityRecovery, writer: GateName::Segments, recovery: RecoveryFence::FenceAndStore(GateName::CapacityRecovery), permit_existing: true, format: 1 };
    let orphan = existing_admission(&worker, Some(9u8));
    let fresh = existing_admission::<u8>(&worker, None);
    let stored = existing_admission(&ordinary, Some(9u8));
    assert(orphan is Conflict && fresh is Fence && (stored matches ExistingAdmission::Existing(value) && value == 9)); // checks writer_existing_admission_rule with writer_admission_client::pending_worker_requires_fresh_receipt in agent_log_strand_c::writer_admission_keeps_namespace_and_fences
    let proof = GateProof { name: GateName::CapacityRecovery, revision: 11 };
    let pending_record = stored_recovery_proof(&worker.recovery, Some(proof));
    let ordinary_record = stored_recovery_proof(&ordinary.recovery, Some(proof));
    assert(pending_record is None && ordinary_record == Some(proof)); // checks writer_recovery_proof_rule with writer_admission_client::pending_worker_requires_fresh_receipt in agent_log_strand_c::writer_admission_keeps_namespace_and_fences
}

pub fn signed_position_bounds_are_exact() {
    let zero = signed_admission_position(0, 0);
    let boundary = signed_admission_position(i64::MAX as u64, 5);
    let bad_revision = signed_admission_position(i64::MAX as u64 + 1, 5);
    let bad_sequence = signed_admission_position(5, u64::MAX);
    assert(zero == Some((0, 0)) && boundary == Some((i64::MAX, 5)) && bad_revision is None && bad_sequence is None); // checks writer_admission_position_rule with writer_admission_client::signed_position_bounds_are_exact in agent_log_strand_c::writer_admission_keeps_namespace_and_fences
}

}
