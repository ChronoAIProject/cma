verus! {

pub open spec fn sandbox_credential_prerequisite_code(
    refusal: SandboxCredentialRefusal,
    code: &str,
) -> bool {
    &&& (refusal is SetupRequired) <==> (code@ == "sandbox_credential_setup_required"@)
    &&& (refusal is ConnectionsRequired) <==> (code@ == "connections_required"@)
    &&& (refusal is Unavailable) <==> (code@ == "connection_unavailable"@)
}

}
