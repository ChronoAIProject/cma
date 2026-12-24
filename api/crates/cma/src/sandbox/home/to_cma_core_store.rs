//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) fn native_retirement_cleanup(
    home: &HomeVolumeAttachment,
) -> Result<NativePoolCleanup, AdapterError> {
    let origin = home.receipt.native_authority.as_deref().ok_or_else(|| {
        AdapterError::Rejected("retirement has no original native home authority".into())
    })?;
    let member = origin.claim.sandbox_name.as_ref().ok_or_else(|| {
        AdapterError::Rejected("retirement has no original allocation name".into())
    })?;
    let cleanup = NativePoolCleanup {
        request: origin.claim.request.clone(),
        claim: Some(origin.claim.clone()),
        members: vec![NativePoolMember {
            name: member.clone(),
            uid: origin.sandbox_uid.clone(),
            pvc_uid: Some(origin.pvc_uid.clone()),
        }],
    };
    cleanup.validate()?;
    Ok(cleanup)
}

pub(crate) fn mark_home_released(
    home: &mut SandboxHome,
    sandbox_id: &SandboxId,
) -> Result<(), AdapterError> {
    let invalid =
        |error: layer2_core::sandbox::SandboxModelError| AdapterError::Rejected(error.to_string());
    home.validate(sandbox_id).map_err(invalid)?;
    let attachment = home.attachment();
    if let Some(native) = home.native_pool.as_mut() {
        if native.cleanup.is_none() {
            native.cleanup = Some(match attachment.as_ref() {
                Some(attachment) if attachment.receipt.native_authority.is_some() => {
                    native_retirement_cleanup(attachment)?
                }
                _ => NativePoolCleanup {
                    request: native.request.clone(),
                    claim: native.claim.clone(),
                    members: Vec::new(),
                },
            });
        }
        native.cleaned = true;
    }
    home.released = true;
    home.validate(sandbox_id).map_err(invalid)
}

pub(crate) fn original_native_runtime_id(home: &SandboxHome) -> Option<String> {
    let authority = home.receipt.as_ref()?.native_authority.as_ref()?;
    let name = authority.claim.sandbox_name.as_ref()?;
    Some(format!("agent-sandbox:{name}:{}", authority.sandbox_uid))
}
