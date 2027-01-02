use cma_operation_runner::fenced_timeout::create_credential_dispatch::{
    create_credential_dispatch, create_credential_dispatch_result,
    CreateCredentialAction as Action, CreateCredentialObservation as Observation,
    CreateCredentialSource as Source,
};
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::lease::lease_facts;
use cma_types::SandboxId;
use vstd::prelude::*;

verus! {

proof fn create_credential_dispatch_has_one_answer<P, M, E, V, T>(
    observed: Observation<'_, P, M, E, V, T>,
    first: Action<'_, M, E, T>,
    second: Action<'_, M, E, T>,
)
    requires
        create_credential_dispatch_result(observed, first),
        create_credential_dispatch_result(observed, second),
    ensures first == second,
{
}

pub fn check_create_credential_dispatch(
    cold: &OperationContext,
    prepared: &OperationContext,
    rollback: &OperationContext,
    foreign: &SandboxId,
    saved_generation: u64,
    material: u32,
    store_error: u16,
    sampled_at: u64,
)
    requires
        lease_facts(&cold.lease).1 is ProvisionSandbox,
        lease_facts(&cold.lease).7 is Executing,
        lease_facts(&prepared.lease).1 is ClaimPreparedSandbox,
        lease_facts(&prepared.lease).7 is Executing,
        lease_facts(&rollback.lease).1 is ClaimPreparedSandbox,
        lease_facts(&rollback.lease).7 is FencingRollback,
        foreign.0@ != cold.sandbox_id.0@,
        saved_generation > 1,
{
    let cold_gate = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Admission(&cold.sandbox_id, cold),
    );
    let prepared_gate = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Admission(&prepared.sandbox_id, prepared),
    );
    let denied = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Admission(foreign, cold),
    );
    let stale_phase = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Admission(&rollback.sandbox_id, rollback),
    );
    let valid = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Validated(Ok(())),
    );
    let invalid = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Validated(Err(9)),
    );
    let supplied = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Source(Source::Provided, &cold.sandbox_id, saved_generation),
    );
    let bound = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Source(Source::Binding, &prepared.sandbox_id, saved_generation),
    );
    let connected = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Source(Source::ManagedConnection, &prepared.sandbox_id, 0),
    );
    let issue = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Managed(None, 0, prepared, sampled_at),
    );
    let pending_value = 12u8;
    let pending = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Managed(Some(&pending_value), 0, cold, sampled_at),
    );
    let later = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Managed(None, saved_generation, cold, sampled_at),
    );
    let found = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Supplied(Ok(Some(material))),
    );
    let absent = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Supplied(Ok(None)),
    );
    let failed = create_credential_dispatch::<u8, u32, u16, u8, u64>(
        Observation::Supplied(Err(store_error)),
    );
    let ghost expected =
        (cold_gate is Validate) && (prepared_gate is Validate)
        && (denied is InvalidAdmission) && (stale_phase is InvalidAdmission)
        && (valid is ReadSource) && (invalid is InvalidAdmission)
        && supplied == Action::ReadSupplied(&cold.sandbox_id, saved_generation)
        && bound == Action::ReadSupplied(&prepared.sandbox_id, saved_generation)
        && (connected is CheckManaged)
        && issue == Action::IssueManaged(prepared, 1, sampled_at)
        && (pending is Uncertain) && (later is Uncertain)
        && found == Action::QualifySupplied(material)
        && (absent is Uncertain) && failed == Action::StoreFailure(store_error);
    assert(expected); // checks create_credential_dispatch_result with create_credential_dispatch_client::check_create_credential_dispatch in create_credential_dispatch::create_credentials_keep_admission_and_exact_effect_inputs
}

}
