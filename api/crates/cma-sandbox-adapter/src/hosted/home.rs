//! Render the initialized Home mount layout without assigning storage authority.

use super::{
    attachment_upload::home_mode,
    home_mount_policy::{home_mounts, HomeMount},
};
use cma_runtime_wire::home_volume::HomeVolumeMode;

pub use super::home_mount_policy::TRANSFER_ROOT;

pub struct HomeMountPlan<'a> {
    pub identity: String,
    pub claim_name: &'a str,
    pub mounts: [HomeMount<'a>; 3],
}

// formal: blocked — Use the original attachment validation and identity before rendering its borrowed mount plan. | Typed Home validation and identity encoding | Honor the actual optional attachment and the checked home_mounts layout. | hosted_home::render_requires_attachment_validation_before_identity
pub fn render<'a, Home, E>(
    home: Option<&'a Home>,
    sandbox: &str,
    home_directory: &'a str,
    validate: impl FnOnce(&Home, &str) -> Result<(), E>,
    identity: impl FnOnce(&Home) -> Result<String, E>,
    storage: impl FnOnce(&'a Home) -> (HomeVolumeMode, &'a str),
) -> Result<Option<HomeMountPlan<'a>>, E> {
    let Some(home) = home else {
        return Ok(None);
    };
    validate(home, sandbox)?;
    let identity = identity(home)?;
    let (mode, claim_name) = storage(home);
    Ok(Some(HomeMountPlan {
        identity,
        claim_name,
        mounts: home_mounts(home_mode(mode), home_directory),
    }))
}
