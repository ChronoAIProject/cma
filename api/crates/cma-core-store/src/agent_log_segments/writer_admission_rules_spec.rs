use crate::agent_log_reader_rules::publication_worker_namespace;

verus! {

pub open spec fn writer_admission_plan_rule(key: &str, entry: AdmissionEntry, plan: Option<AdmissionPlan>) -> bool {
    let worker_key = publication_worker_namespace(key, true);
    let permitted = match entry { AdmissionEntry::Ordinary(_) => !worker_key, AdmissionEntry::PendingWorker => worker_key };
    (plan is Some) == permitted && (plan matches Some(plan) ==> {
        &&& plan.writer is Segments
        &&& plan.format == 1
        &&& match entry {
            AdmissionEntry::Ordinary(kind) => plan.kind == kind && plan.permit_existing
                && if kind is CapacityRecovery {
                    plan.recovery matches RecoveryFence::FenceAndStore(gate) && gate is CapacityRecovery
                } else { plan.recovery is Skip },
            AdmissionEntry::PendingWorker => plan.kind is Activation && !plan.permit_existing
                && (plan.recovery matches RecoveryFence::FenceOnly(gate) && gate is CapacityRecovery),
        }
    })
}

pub open spec fn writer_admission_lookup_rule(id: &str, plan: AdmissionLookup) -> bool {
    (plan.collection@, plan.id_field@, plan.id@, plan.snapshot) == ("agent_log_admissions"@, "_id"@, id@, false)
}

pub open spec fn writer_existing_admission_rule<T>(
    plan: &AdmissionPlan, observed: Option<T>, result: ExistingAdmission<T>,
) -> bool {
    match result {
        ExistingAdmission::Existing(value) => plan.permit_existing && observed == Some(value),
        ExistingAdmission::Fence => observed is None,
        ExistingAdmission::Conflict => observed is Some && !plan.permit_existing,
    }
}

pub open spec fn writer_recovery_proof_rule(plan: &RecoveryFence, observed: Option<GateProof>, stored: Option<GateProof>) -> bool {
    if plan is FenceAndStore { stored == observed } else { stored is None }
}

pub open spec fn writer_admission_position_rule(revision: u64, sequence: u64, signed: Option<(i64, i64)>) -> bool {
    (signed is Some) == (revision <= i64::MAX && sequence <= i64::MAX)
        && (signed matches Some((r, s)) ==> (r as int, s as int) == (revision as int, sequence as int))
}

}
