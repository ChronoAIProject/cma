verus! {

pub open spec fn artifact_envelope_result(
    observed: ArtifactEnvelopeAgreement,
    result: Result<(), DocumentError>,
) -> bool {
    let required = set![observed.artifact_id, observed.agent_id, observed.binding, observed.schema_version];
    match result {
        Ok(()) => !required.contains(false),
        Err(error) => error == DocumentError::Corrupt && required.contains(false),
    }
}

}
