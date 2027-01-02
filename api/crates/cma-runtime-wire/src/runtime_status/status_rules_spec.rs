use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn status_evidence_projection(
    identity: (&String, u64, &String, &String), state: (bool, bool, bool, u16), evidence: StatusEvidence,
) -> bool {
    &&& evidence.sandbox_id@ == identity.0@
    &&& evidence.generation == identity.1
    &&& evidence.home_identity@ == identity.2@
    &&& evidence.boot_id@ == identity.3@
    &&& (evidence.installation_ready, evidence.credential_ready, evidence.restore_pending, evidence.agent_processes) == state
}

pub open spec fn status_observation_matches(
    sandbox_id: &str, generation: u64, home_identity: &str, evidence: StatusEvidence,
) -> bool {
    &&& (sandbox_id@, generation, home_identity@)
        == (evidence.sandbox_id@, evidence.generation, evidence.home_identity@)
    &&& crate::runtime_ledger_maintenance::ledger_hex_rule(evidence.boot_id.spec_bytes(), 32)
    &&& evidence.agent_processes <= 16
    &&& evidence.installation_ready ==> !evidence.restore_pending
    &&& evidence.credential_ready ==> evidence.installation_ready || evidence.restore_pending
    &&& evidence.agent_processes > 0 ==> evidence.installation_ready
}

pub open spec fn runtime_status_agreement_rule(
    sandbox_id: &str, generation: u64, home_identity: &str, evidence: StatusEvidence,
    result: Result<(), StatusRefusal>,
) -> bool {
    if !super::runtime_status_request_rule(sandbox_id@, generation, home_identity.spec_bytes(), Ok(())) {
        result == Err(StatusRefusal::InvalidRequest)
    } else {
        let exact = status_observation_matches(sandbox_id, generation, home_identity, evidence);
        (result == Ok(()) && exact) || (result == Err(StatusRefusal::InvalidObservation) && !exact)
    }
}

pub open spec fn runtime_status_readiness_rule(
    evidence: StatusEvidence, result: Result<ReadyIdentity, StatusRefusal>,
) -> bool {
    let valid = super::runtime_status_request_rule(
        evidence.sandbox_id@, evidence.generation, evidence.home_identity.spec_bytes(), Ok(()),
    );
    if !valid {
        result matches Err(StatusRefusal::InvalidRequest)
    } else if !status_observation_matches(
        evidence.sandbox_id, evidence.generation, evidence.home_identity, evidence,
    ) {
        result matches Err(StatusRefusal::InvalidObservation)
    } else {
        match result {
            Ok(identity) => evidence.installation_ready && evidence.credential_ready
                && !evidence.restore_pending
                && (identity.sandbox_id@, identity.generation, identity.home_identity@, identity.boot_id@)
                    == (evidence.sandbox_id@, evidence.generation, evidence.home_identity@, evidence.boot_id@),
            Err(StatusRefusal::Unready) => !evidence.installation_ready || !evidence.credential_ready
                || evidence.restore_pending,
            Err(_) => false,
        }
    }
}

pub open spec fn runtime_status_refusal_rule(
    refusal: StatusRefusal, result: (bool, &'static str),
) -> bool {
    (match refusal {
        StatusRefusal::InvalidRequest => result.1@ == "runtime status identity is invalid"@,
        StatusRefusal::InvalidObservation => result.1@ == "runtime status does not prove the requested identity"@,
        StatusRefusal::Unready => result.1@ == "agent_process_restart_runtime_unready"@,
    }) && result.0 == (refusal is Unready)
}

}
