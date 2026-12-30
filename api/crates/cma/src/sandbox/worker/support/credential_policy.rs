use crate::sandbox::credential::CredentialMaterial;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};

pub(in crate::sandbox::worker) use cma_sandbox_ops::worker::credential_policy::{
    credential_rotation_at, credential_valid_for_delivery,
};

pub(in crate::sandbox::worker) fn material_matches(
    sandbox: &Sandbox,
    pending: &SandboxCredentialAuthority,
    material: &CredentialMaterial,
) -> bool {
    material.sandbox_id == sandbox.id
        && material.owner == sandbox.owner
        && material.source == sandbox.credential.source
        && material.matches_source()
        && material.matches_connection(sandbox)
        && &material.authority == pending
}
