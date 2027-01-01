use cma_sandbox_domain::failed_provision_record::{
    failed_provision_preserved, SandboxFailedRuntimeProvision,
};
use cma_sandbox_domain::home_recovery_records::SandboxHomeRecovery;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
use cma_types::SubjectId;
use vstd::prelude::*;

verus! {

pub fn check_retained_failed_provision(
    current: &SandboxFailedRuntimeProvision,
    next: &SandboxFailedRuntimeProvision,
) {
    let equal = failed_provision_preserved(Some(current), Some(next));
    assert(equal ==> current.home.source_generation == next.home.source_generation); // checks failed_provision_preservation_rule with failed_provision_preservation_client::check_retained_failed_provision in failed_provision_preservation::failed_provision_requires_the_exact_held_evidence
    assert(equal ==> current.owner.0@ == next.owner.0@);
    let stored = current.operation.observe();
    let candidate = next.operation.observe();
    assert(equal ==> stored.until_ms == candidate.until_ms);
    assert(equal ==> (current.home.resume_pause is None) == (next.home.resume_pause is None));
    let absent = failed_provision_preserved(None, None);
    let erased = failed_provision_preserved(Some(current), None);
    assert(absent && !erased);

    let operation = ActiveOpLease::successor(
        None, "image-change".to_owned(), MajorOpKind::UpdateSandboxImage, "member".to_owned(), 1,
    );
    if let Some(operation) = operation {
        let stored = SandboxFailedRuntimeProvision {
            owner: SubjectId("owner".to_owned()),
            reservation: SandboxRuntimeProvisionReservation {
                operation_id: "image-change".to_owned(), generation: 3,
            },
            operation,
            source: RuntimeBinding {
                runtime_id: "runtime".to_owned(), boot_id: None, runtime_version: "image".to_owned(),
                provision_generation: Some(2), bound_at: "bound".to_owned(),
            },
            home: SandboxHomeRecovery {
                home_identity: "home".to_owned(), source_generation: 2, resume_pause: None,
            },
        };
        let retained = failed_provision_preserved(Some(&stored), Some(&stored));
        assert(retained);
    }
}

} // verus!
