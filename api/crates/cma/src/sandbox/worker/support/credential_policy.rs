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
    material.belongs_to(sandbox) && &material.authority == pending
}
