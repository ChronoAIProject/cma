//! Supply the provider request fields for the retained Home mount plan.

use crate::provider::{ProviderPersistentVolumeClaim, ProviderSandboxRequest, ProviderVolume};
use crate::{HomeVolumeAttachment, SandboxSpec};
use cma_sandbox_adapter::hosted_home;

pub(super) use hosted_home::TRANSFER_ROOT;

// formal: blocked — Apply the exact validated Home plan to the existing provider request. | Typed Home identity and provider request fields | Send the original Home to the checked mount plan and retain the existing metadata and volume flags. | mounted_home_pins_storage_generation_and_keeps_all_writable_state_on_one_disk
pub(super) fn render(
    request: &mut ProviderSandboxRequest,
    spec: &SandboxSpec,
) -> crate::Result<()> {
    let Some(plan) = hosted_home::render(
        spec.home_volume.as_deref(),
        &spec.sandbox_id,
        &spec.home_directory,
        HomeVolumeAttachment::validate_for,
        HomeVolumeAttachment::identity,
        |home| {
            (
                home.request.policy.mode,
                home.receipt.storage_reference.as_str(),
            )
        },
    )?
    else {
        return Ok(());
    };
    request
        .metadata
        .insert("cma/home-identity".into(), plan.identity.clone());
    request
        .env
        .insert("CHRONO_RUNTIME_HOME_IDENTITY".into(), plan.identity);
    for mount in plan.mounts {
        request.volumes.push(ProviderVolume {
            name: mount.name.into(),
            pvc: ProviderPersistentVolumeClaim {
                claim_name: plan.claim_name.into(),
                create_if_not_exists: false,
                delete_on_sandbox_termination: false,
            },
            mount_path: mount.mount_path.into(),
            read_only: false,
            sub_path: Some(mount.sub_path.into()),
        });
    }
    Ok(())
}
