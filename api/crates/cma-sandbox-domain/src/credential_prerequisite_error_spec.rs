verus! {

pub open spec fn credential_prerequisite_error_rule(
    error: &SandboxCredentialPrerequisiteError,
    code: &str,
) -> bool {
    let refusal = match error {
        SandboxCredentialPrerequisiteError::SetupRequired => SandboxCredentialRefusal::SetupRequired,
        SandboxCredentialPrerequisiteError::ConnectionsRequired { .. } => SandboxCredentialRefusal::ConnectionsRequired,
        SandboxCredentialPrerequisiteError::Unavailable(_) => SandboxCredentialRefusal::Unavailable,
    };
    sandbox_credential_prerequisite_code(refusal, code)
}

pub open spec fn sandbox_credential_prerequisite_code(
    refusal: SandboxCredentialRefusal,
    code: &str,
) -> bool {
    &&& (refusal is SetupRequired) <==> (code@ == "sandbox_credential_setup_required"@)
    &&& (refusal is ConnectionsRequired) <==> (code@ == "connections_required"@)
    &&& (refusal is Unavailable) <==> (code@ == "connection_unavailable"@)
}

}
