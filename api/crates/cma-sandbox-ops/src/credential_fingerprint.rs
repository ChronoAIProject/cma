use crate::credential_material::CredentialError;
use layer2_core::ServiceId;

// formal: blocked — Hash the unchanged admitted service list using the existing canonical digest | credential_material::replayed_material_rule
pub fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}
