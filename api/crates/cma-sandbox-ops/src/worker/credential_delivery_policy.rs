use crate::credential_material::{credential_authority_identity, CredentialMaterial};
use crate::credential_material_rules::delivery_material_matches;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};

// formal: core — Qualify the material's existing ownership, source and connection, then pass both complete authorities into the delivery rule. | credential_material_rules::delivery_material_matches
pub fn material_matches(
    sandbox: &Sandbox,
    pending: &SandboxCredentialAuthority,
    material: &CredentialMaterial,
) -> bool {
    delivery_material_matches(
        material.belongs_to(sandbox),
        credential_authority_identity(&material.authority),
        credential_authority_identity(pending),
    )
}
