//! Each returned home change must commit before another external storage effect.

use crate::store::outbox_debts::{HomeReleaseTarget, HomeTarget, PendingIntent};
use layer2_core::sandbox::SandboxHome;
#[cfg(test)]
use layer2_core::DerivedOpKey;
use layer2_core::SandboxId;
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};
use layer3_adapter::{AdapterError, HomeVolumeAttachment, HomeVolumePolicy, SandboxAdapter};

pub(super) async fn next_home(
    adapter: &dyn SandboxAdapter,
    id: &SandboxId,
    current: Option<&SandboxHome>,
    policy: Option<&HomeVolumePolicy>,
) -> Result<Option<SandboxHome>, AdapterError> {
    let Some(home) = current else {
        return policy
            .map(|policy| {
                SandboxHome::reserve(id, policy.clone())
                    .map_err(|error| AdapterError::Rejected(error.to_string()))
            })
            .transpose();
    };
    home.validate(id)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    if home.released {
        return Err(AdapterError::Rejected(
            "released home cannot be provisioned again".into(),
        ));
    }
    if home
        .native_pool
        .as_ref()
        .is_some_and(|native| native.cleaned || native.cleanup.is_some())
    {
        return Err(AdapterError::Rejected(
            "native home is already retiring".into(),
        ));
    }
    let store = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("durable home storage is not configured".into())
    })?;
    if let Some(attachment) = home.attachment() {
        store.verify(&attachment).await?;
        return Ok(None);
    }
    if home.native_pool.is_some() {
        return super::home_native::next(adapter, home).await;
    }
    let receipt = store.prepare(&home.request).await?;
    let mut next = home.clone();
    next.bind(receipt)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    Ok(Some(next))
}

pub(super) async fn release_home(
    adapter: &dyn SandboxAdapter,
    home: &mut SandboxHome,
) -> Result<(), AdapterError> {
    if !home.released {
        if home
            .native_pool
            .as_ref()
            .is_some_and(|native| !native.cleaned)
        {
            return Err(AdapterError::Rejected(
                "native claim and Pod cleanup must finish before home release".into(),
            ));
        }
        let store = adapter.home_volumes().ok_or_else(|| {
            AdapterError::Unsupported("durable home storage is not configured".into())
        })?;
        if let Some(attachment) = home.attachment() {
            store.remove_captures(&attachment).await?;
        }
        store.remove(&home.request, home.receipt.as_ref()).await?;
        home.released = true;
    }
    Ok(())
}

/// Exercise native cleanup using the committed original Home attachment.
/// The native cleanup call waits for Claim, Sandbox and owned Pod absence
/// before qualifying the controller-owned volume for final settlement.
#[cfg(test)]
pub(crate) async fn settle_retiring_native_home(
    adapter: &dyn SandboxAdapter,
    sandbox_id: &SandboxId,
    home: &HomeVolumeAttachment,
    operation: &DerivedOpKey,
) -> Result<String, AdapterError> {
    home.validate_for(sandbox_id.as_str())?;
    let storage = adapter.home_volumes().ok_or_else(|| {
        AdapterError::Unsupported("retirement home storage is unavailable".into())
    })?;
    if !home.request.policy.is_native_vct()
        || !home
            .request
            .scope
            .as_ref()
            .is_some_and(|scope| storage.accepts_scope(scope))
    {
        return Err(AdapterError::Rejected(
            "retirement home provider scope is inconsistent".into(),
        ));
    }
    let pools = adapter
        .native_pools_for_home(&home.request)?
        .ok_or_else(|| {
            AdapterError::Unsupported("retirement allocation authority is unavailable".into())
        })?;
    let cleanup = native_retirement_cleanup(home)?;
    pools.cleanup(&cleanup).await?;
    let proof = storage.observe_native_home_finality(home).await?;
    if proof.home() != home {
        return Err(AdapterError::Rejected(
            "retirement finality refers to another home".into(),
        ));
    }
    tracing::debug!(sandbox_id = %sandbox_id, "Original retirement home is absent");
    layer3_adapter::provider_request_digest(&(
        "sandbox_retirement_home_absent",
        operation.as_str(),
        proof.home().identity()?,
    ))
}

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

pub(crate) fn original_home_targets(
    home: &SandboxHome,
) -> Result<Vec<HomeReleaseTarget>, AdapterError> {
    if let (Some(attachment), Some(cleanup)) = (
        home.attachment(),
        home.native_pool
            .as_ref()
            .and_then(|native| native.cleanup.as_ref()),
    ) {
        if attachment.receipt.native_authority.is_some() {
            let combined = combine_retirement_cleanup(&attachment, cleanup)?;
            return Ok(vec![HomeReleaseTarget::Reservation(Box::new(combined))]);
        }
    }
    let mut targets = Vec::new();
    if let Some(receipt) = &home.receipt {
        let (id, uid) = if let Some(native) = &receipt.native_authority {
            let name = native.claim.sandbox_name.as_ref().ok_or_else(|| {
                AdapterError::Rejected("native allocation has no admitted member name".into())
            })?;
            (name, &native.sandbox_uid)
        } else {
            (&receipt.storage_reference, &receipt.storage_generation)
        };
        targets.push(HomeReleaseTarget::Confirmed(Box::new(HomeTarget {
            allocation_id: id.clone(),
            allocation_uid: uid.clone(),
            home: home.request.clone(),
            receipt: Some(receipt.clone()),
        })));
    }
    if let Some(native) = &home.native_pool {
        let cleanup = match &native.cleanup {
            Some(cleanup) => Some(cleanup.clone()),
            None if home.receipt.is_none() => Some(NativePoolCleanup {
                request: native.request.clone(),
                claim: native.claim.clone(),
                members: Vec::new(),
            }),
            None => None,
        };
        if let Some(cleanup) = cleanup {
            cleanup.validate()?;
            targets.push(HomeReleaseTarget::Reservation(Box::new(cleanup)));
        }
    }
    Ok(targets)
}

pub(crate) fn retirement_home_intent(mut targets: Vec<HomeReleaseTarget>) -> Option<PendingIntent> {
    if targets.len() > 1 {
        return Some(PendingIntent::HomeReleaseGroup(targets));
    }
    Some(match targets.pop()? {
        HomeReleaseTarget::Confirmed(home) => PendingIntent::HomeStorageRelease(home),
        HomeReleaseTarget::Reservation(reservation) => {
            PendingIntent::HomeReservationRelease(reservation)
        }
    })
}

fn combine_retirement_cleanup(
    attachment: &HomeVolumeAttachment,
    retained: &NativePoolCleanup,
) -> Result<NativePoolCleanup, AdapterError> {
    let receipt = native_retirement_cleanup(attachment)?;
    let invalid =
        || AdapterError::Rejected("retirement home and cleanup authority disagree".into());
    let mut cleanup = retained.clone();
    if cleanup.request != receipt.request {
        return Err(invalid());
    }
    let claim = receipt.claim.ok_or_else(invalid)?;
    if let Some(original) = &mut cleanup.claim {
        if original.name != claim.name
            || original.uid != claim.uid
            || original
                .sandbox_name
                .as_ref()
                .is_some_and(|name| Some(name) != claim.sandbox_name.as_ref())
        {
            return Err(invalid());
        }
        original.sandbox_name = claim.sandbox_name;
    } else {
        cleanup.claim = Some(claim);
    }
    for recorded in receipt.members {
        if let Some(member) = cleanup
            .members
            .iter_mut()
            .find(|member| member.name == recorded.name)
        {
            if member.uid != recorded.uid
                || member
                    .pvc_uid
                    .as_ref()
                    .is_some_and(|uid| Some(uid) != recorded.pvc_uid.as_ref())
            {
                return Err(invalid());
            }
            member.pvc_uid = recorded.pvc_uid;
        } else {
            cleanup.members.push(recorded);
        }
    }
    cleanup.validate()?;
    Ok(cleanup)
}

pub(crate) fn original_native_runtime_id(home: &SandboxHome) -> Option<String> {
    let authority = home.receipt.as_ref()?.native_authority.as_ref()?;
    let name = authority.claim.sandbox_name.as_ref()?;
    Some(format!("agent-sandbox:{name}:{}", authority.sandbox_uid))
}

pub(crate) fn retirement_home_payload_covers(
    payload: &mongodb::bson::Document,
    target: &HomeReleaseTarget,
) -> bool {
    use mongodb::bson;
    if let Some(targets) = payload.get("targets") {
        return bson::deserialize_from_bson::<Vec<HomeReleaseTarget>>(targets.clone())
            .is_ok_and(|targets| targets.contains(target));
    }
    match target {
        HomeReleaseTarget::Confirmed(expected) => {
            bson::deserialize_from_document::<HomeTarget>(payload.clone())
                .is_ok_and(|stored| &stored == expected.as_ref())
        }
        HomeReleaseTarget::Reservation(expected) => {
            payload.get("reservation").is_some_and(|reservation| {
                bson::deserialize_from_bson::<NativePoolCleanup>(reservation.clone())
                    .is_ok_and(|stored| &stored == expected.as_ref())
            })
        }
    }
}
