//! Each returned home change must commit before another external storage effect.

use crate::store::outbox_debts::{HomeReleaseTarget, HomeTarget, PendingIntent};
use layer2_core::sandbox::SandboxHome;
use layer2_core::SandboxId;
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};
use layer3_adapter::{AdapterError, HomeVolumeAttachment, HomeVolumePolicy, SandboxAdapter};

mod to_cma_core_store;
pub(crate) use to_cma_core_store::mark_home_released;
pub(crate) use to_cma_core_store::native_retirement_cleanup;
pub(crate) use to_cma_core_store::original_native_runtime_id;
mod to_cma_pools;
pub(super) use to_cma_pools::next_home;
pub(super) use to_cma_pools::release_home;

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
    if targets.len() > 1 || matches!(targets.first(), Some(HomeReleaseTarget::Dispatched(_))) {
        return Some(PendingIntent::HomeReleaseGroup(targets));
    }
    Some(match targets.pop()? {
        HomeReleaseTarget::Dispatched(_) => unreachable!("dispatched Homes use grouped finality"),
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
        HomeReleaseTarget::Dispatched(_) => false,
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
