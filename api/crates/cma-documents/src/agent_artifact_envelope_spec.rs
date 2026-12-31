verus! {

pub open spec fn artifact_envelope_result(
    observed: ArtifactEnvelopeAgreement,
    result: Result<(), DocumentError>,
) -> bool {
    let equal_fields = (observed.artifact_id, observed.agent_id, observed.binding, observed.schema_version);
    result == if equal_fields == (true, true, true, true) { Ok(()) } else { Err(DocumentError::Corrupt) }
}

}
