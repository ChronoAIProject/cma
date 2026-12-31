use crate::lease::lease_facts;
use crate::runtime_binding::exact_runtime_binding_fields;

verus! {

pub open spec fn retained_failed_home(home: &SandboxHomeRecovery)
    -> (Seq<char>, u64, Option<Option<Seq<char>>>)
{
    let pause = match &home.resume_pause {
        None => None,
        Some(pause) => Some(match &pause.notice {
            None => None,
            Some(notice) => Some(notice@),
        }),
    };
    (home.home_identity@, home.source_generation, pause)
}

pub open spec fn failed_provision_identity(failure: &SandboxFailedRuntimeProvision)
    -> (Seq<char>, Seq<char>, u64)
{
    (failure.owner.0@, failure.reservation.operation_id@, failure.reservation.generation)
}

pub open spec fn failed_provision_preservation_rule(
    current: Option<&SandboxFailedRuntimeProvision>,
    next: Option<&SandboxFailedRuntimeProvision>,
    equal: bool,
) -> bool {
    equal <==> (current is None && next is None)
        || (current is Some && next is Some
            && failed_provision_identity(current->0) == failed_provision_identity(next->0)
            && lease_facts(&current->0.operation) == lease_facts(&next->0.operation)
            && exact_runtime_binding_fields(&current->0.source) == exact_runtime_binding_fields(&next->0.source)
            && retained_failed_home(&current->0.home) == retained_failed_home(&next->0.home))
}

} // verus!
