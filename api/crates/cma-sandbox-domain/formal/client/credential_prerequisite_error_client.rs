use cma_sandbox_domain::{SandboxCredentialPrerequisiteError, SandboxCredentialRefusal};

verus! {

pub fn check_sandbox_credential_prerequisite_code(refusal: SandboxCredentialRefusal) {
    let setup = SandboxCredentialRefusal::SetupRequired.code();
    assert(setup@ == "sandbox_credential_setup_required"@); // checks sandbox_credential_prerequisite_code with check_sandbox_credential_prerequisite_code in sandbox_credential_prerequisite_codes
    let connections = SandboxCredentialRefusal::ConnectionsRequired.code();
    assert(connections@ == "connections_required"@);
    let unavailable = SandboxCredentialRefusal::Unavailable.code();
    assert(unavailable@ == "connection_unavailable"@);
    let code = refusal.code();
    assert((refusal is SetupRequired) == (code@ == "sandbox_credential_setup_required"@));
    assert((refusal is ConnectionsRequired) == (code@ == "connections_required"@));
    assert((refusal is Unavailable) == (code@ == "connection_unavailable"@));
}

pub fn check_credential_error() {
    let code = SandboxCredentialPrerequisiteError::SetupRequired.code();
    assert(code@ == "sandbox_credential_setup_required"@); // checks credential_prerequisite_error_rule with check_credential_error in sandbox_credential_prerequisite_codes
}

}
