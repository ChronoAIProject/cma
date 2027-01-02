use cma_runtime_wire::runtime_status::validate_status_request;

verus! {

pub fn status_request_requires_positive_generation(sandbox: &str, home: &str)
    requires
        sandbox@ =~= seq!['s'],
        sandbox.spec_bytes() =~= seq![b's'],
        home.spec_bytes().len() == 43,
        forall |i: int| 0 <= i < 43 ==> #[trigger] home.spec_bytes()[i] == b'a',
{
    let valid = validate_status_request(sandbox, 1, home);
    let invalid = validate_status_request(sandbox, 0, home);
    assert(valid is Ok && (invalid matches Err(message) && message@ == "runtime status identity is invalid"@)); // checks runtime_status_request_rule with status_request_requires_positive_generation in startup_policy::runtime_status_request_keeps_identity_refusals
}

}

mod status_observation_client {
    use cma_runtime_wire::runtime_status::{
        StatusEvidence, StatusRefusal, project_evidence, ready_identity, refusal_message, validate_observation,
    };
    use vstd::prelude::*;
    use vstd::string::StringSliceAdditionalSpecFns;

    verus! {

    pub fn status_evidence_keeps_every_input(
        identity: (&String, u64, &String, &String), state: (bool, bool, bool, u16),
    ) {
        let projected = project_evidence(identity, state);
        assert(projected.sandbox_id@ == identity.0@ // checks status_evidence_projection with status_observation_client::status_evidence_keeps_every_input in startup_policy::runtime_status_binds_identity_and_readiness_in_refusal_order
            && projected.generation == identity.1
            && projected.home_identity@ == identity.2@
            && projected.boot_id@ == identity.3@
            && (projected.installation_ready, projected.credential_ready, projected.restore_pending, projected.agent_processes) == state);
    }

    pub fn status_observation_keeps_request_precedence_and_process_limit(
        sandbox: &str, generation: u64, home: &str, boot: &str,
    )
        requires
            sandbox@ =~= seq!['s'],
            sandbox.spec_bytes() =~= seq![b's'],
            generation > 0,
            home.spec_bytes().len() == 43,
            forall |i: int| 0 <= i < 43 ==> #[trigger] home.spec_bytes()[i] == b'a',
            boot.spec_bytes().len() == 32,
            forall |i: int| 0 <= i < 32 ==> #[trigger] boot.spec_bytes()[i] == b'b',
    {
        let ready = StatusEvidence {
            sandbox_id: sandbox,
            generation,
            home_identity: home,
            boot_id: boot,
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 16,
        };
        let excess = StatusEvidence { agent_processes: 17, ..ready };
        let exact = validate_observation(sandbox, generation, home, ready);
        let too_many = validate_observation(sandbox, generation, home, excess);
        let invalid_request = validate_observation(sandbox, 0, home, excess);
        assert(exact == Ok(()) && too_many == Err(StatusRefusal::InvalidObservation) && invalid_request == Err(StatusRefusal::InvalidRequest)); // checks runtime_status_agreement_rule with status_observation_client::status_observation_keeps_request_precedence_and_process_limit in startup_policy::runtime_status_binds_identity_and_readiness_in_refusal_order
    }

    pub fn status_ready_returns_original_coordinates_and_refuses_pending_restore(
        sandbox: &str, generation: u64, home: &str, boot: &str,
    )
        requires
            sandbox@ =~= seq!['s'],
            sandbox.spec_bytes() =~= seq![b's'],
            generation > 0,
            home.spec_bytes().len() == 43,
            forall |i: int| 0 <= i < 43 ==> #[trigger] home.spec_bytes()[i] == b'a',
            boot.spec_bytes().len() == 32,
            forall |i: int| 0 <= i < 32 ==> #[trigger] boot.spec_bytes()[i] == b'b',
    {
        let ready = StatusEvidence {
            sandbox_id: sandbox,
            generation,
            home_identity: home,
            boot_id: boot,
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 16,
        };
        let restoring = StatusEvidence {
            installation_ready: false,
            restore_pending: true,
            agent_processes: 0,
            ..ready
        };
        let inconsistent = StatusEvidence { restore_pending: false, ..restoring };
        let exact = ready_identity(ready);
        let pending = ready_identity(restoring);
        let invalid = ready_identity(inconsistent);
        assert(exact matches Ok(id) // checks runtime_status_readiness_rule with status_observation_client::status_ready_returns_original_coordinates_and_refuses_pending_restore in startup_policy::runtime_status_binds_identity_and_readiness_in_refusal_order
            && id.sandbox_id@ == sandbox@ && id.generation == generation
            && id.home_identity@ == home@ && id.boot_id@ == boot@
            && (pending matches Err(StatusRefusal::Unready))
            && (invalid matches Err(StatusRefusal::InvalidObservation)));
    }

    pub fn status_refusal_keeps_distinct_messages_and_kind() {
        let invalid_request = refusal_message(StatusRefusal::InvalidRequest);
        let invalid_observation = refusal_message(StatusRefusal::InvalidObservation);
        let unready = refusal_message(StatusRefusal::Unready);
        assert(!invalid_request.0 && !invalid_observation.0 && unready.0 // checks runtime_status_refusal_rule with status_observation_client::status_refusal_keeps_distinct_messages_and_kind in startup_policy::runtime_status_binds_identity_and_readiness_in_refusal_order
            && invalid_request.1@ == "runtime status identity is invalid"@
            && invalid_observation.1@ == "runtime status does not prove the requested identity"@
            && unready.1@ == "agent_process_restart_runtime_unready"@);
    }

    }
}
