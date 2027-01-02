//! Each returned home change must commit before another external storage effect.

use crate::store::outbox_debts::{HomeReleaseTarget, HomeTarget, PendingIntent};
use layer2_core::sandbox::SandboxHome;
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

// formal: open — The original provider cleanup validator and error rendering are synchronous boundaries. | layer3_adapter::home_validation::retirement_home_cleanup proves the origin and name refusal and all original references. | sandbox::home::tests::retirement_cleanup_keeps_original_authority_and_refusal
pub(crate) fn native_retirement_cleanup(
    home: &HomeVolumeAttachment,
) -> Result<NativePoolCleanup, AdapterError> {
    use layer3_adapter::home_validation::{
        RetirementHomeOrigin, RetirementHomeRefusal, retirement_home_cleanup,
    };

    let origin = home
        .receipt
        .native_authority
        .as_deref()
        .map(|origin| RetirementHomeOrigin {
            request: &origin.claim.request,
            claim: &origin.claim,
            assigned: origin.claim.sandbox_name.as_deref(),
            sandbox_uid: &origin.sandbox_uid,
            pvc_uid: &origin.pvc_uid,
        });
    let plan = retirement_home_cleanup(origin).map_err(|refusal| {
        AdapterError::Rejected(
            match refusal {
                RetirementHomeRefusal::MissingOrigin => {
                    "retirement has no original native home authority"
                }
                RetirementHomeRefusal::MissingName => "retirement has no original allocation name",
            }
            .into(),
        )
    })?;
    let cleanup = NativePoolCleanup {
        request: plan.request.clone(),
        claim: Some(plan.claim.clone()),
        members: vec![NativePoolMember::new(
            plan.name.to_owned(),
            plan.sandbox_uid.to_owned(),
            Some(plan.pvc_uid.to_owned()),
        )],
    };
    cleanup.validate()?;
    Ok(cleanup)
}

// formal: blocked — Validate the exact decoded Home, apply its selected released postimage and validate again. | retained provider Home types | retirement_home_plan selects whether to preserve or construct cleanup and sets the two flags. | store::sandbox_transactions::atomic_retire::operator_recovery::tests::legacy_operator_retirement_recovers_once_and_waits_for_original_cleanup
pub(crate) fn mark_home_released(
    home: &mut SandboxHome,
    sandbox_id: &SandboxId,
) -> Result<(), AdapterError> {
    use cma_operation_runner::fenced_timeout::retire_sandbox_rules::{
        retirement_home_plan, RetirementHomeCleanup,
    };

    let invalid =
        |error: layer2_core::sandbox::SandboxModelError| AdapterError::Rejected(error.to_string());
    home.validate(sandbox_id).map_err(invalid)?;
    let attachment = home.attachment();
    let plan = retirement_home_plan(
        home.native_pool
            .as_ref()
            .map(|native| native.cleanup.is_some()),
        attachment
            .as_ref()
            .map(|attachment| (attachment, attachment.receipt.native_authority.is_some())),
    );
    if let Some(native) = home.native_pool.as_mut() {
        match plan.cleanup {
            RetirementHomeCleanup::Keep => {}
            RetirementHomeCleanup::RecordAttachment(attachment) => {
                native.cleanup = Some(native_retirement_cleanup(attachment)?);
            }
            RetirementHomeCleanup::RecordReservation => {
                native.cleanup = Some(NativePoolCleanup {
                    request: native.request.clone(),
                    claim: native.claim.clone(),
                    members: Vec::new(),
                });
            }
        }
        native.cleaned = plan.native_cleaned;
    }
    home.released = plan.home_released;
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

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::HomeVolumeReceipt;
    use layer3_adapter::agent_sandbox::NativePoolHomeOrigin;
    use serde_json::json;

    #[test]
    fn retirement_cleanup_keeps_original_authority_and_refusal() {
        let policy = json!({
            "mode": "native_vct_full_home_v2",
            "storage_class": "storage",
            "capacity_gib": 8
        });
        let request = json!({
            "pool": {
                "spec": {
                    "cold_canary": false,
                    "generation": 0,
                    "image": {
                        "uri": format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                        "labels": {
                            "dev.chrono.cma.runtime-contract": "4",
                            "dev.chrono.cma.runtime-bootstrap": "1",
                            "dev.chrono.cma.home-layout": "2"
                        }
                    },
                    "cpu_millis": 1000,
                    "memory_mib": 2048,
                    "home": policy
                },
                "pod_policy": {"service_account": "runtime", "image_pull_secrets": []},
                "name": "pool",
                "uid": "pool-uid",
                "template_name": "template",
                "template_uid": "template-uid",
                "config_sha256": "a".repeat(64)
            },
            "home": {
                "volume_id": "volume",
                "sandbox_id": "sandbox",
                "policy": policy,
                "scope": "b".repeat(64)
            },
            "runtime_generation": 1
        });
        let claim = serde_json::from_value(json!({
            "request": request,
            "name": "claim",
            "uid": "claim-uid",
            "resource_version": "17",
            "sandbox_name": "member"
        }))
        .unwrap();
        let mut attachment = HomeVolumeAttachment {
            request: serde_json::from_value(request["home"].clone()).unwrap(),
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: "volume".into(),
                request_sha256: String::new(),
                storage_reference: "home-member".into(),
                storage_generation: "pvc-uid".into(),
            },
        };
        assert!(matches!(
            native_retirement_cleanup(&attachment),
            Err(AdapterError::Rejected(message))
                if message == "retirement has no original native home authority"
        ));
        let origin = NativePoolHomeOrigin {
            claim,
            sandbox_uid: "pod-uid".into(),
            pvc_uid: "pvc-uid".into(),
        };
        attachment.receipt.native_authority = Some(Box::new(origin.clone()));
        let cleanup = native_retirement_cleanup(&attachment).unwrap();
        assert_eq!(cleanup.request, origin.claim.request);
        assert_eq!(cleanup.claim.as_ref(), Some(&origin.claim));
        assert_eq!(
            cleanup.members,
            vec![NativePoolMember::new(
                "member".into(),
                "pod-uid".into(),
                Some("pvc-uid".into()),
            )]
        );

        let recorded = attachment.receipt.native_authority.as_mut().unwrap();
        recorded.pvc_uid = "BAD".into();
        recorded.claim.sandbox_name = None;
        assert!(matches!(
            native_retirement_cleanup(&attachment),
            Err(AdapterError::Rejected(message))
                if message == "retirement has no original allocation name"
        ));
        let recorded = attachment.receipt.native_authority.as_mut().unwrap();
        recorded.claim.sandbox_name = Some(String::new());
        assert!(matches!(
            native_retirement_cleanup(&attachment),
            Err(AdapterError::Rejected(message))
                if message == "native cleanup authority is invalid"
        ));
        let recorded = attachment.receipt.native_authority.as_mut().unwrap();
        recorded.claim.sandbox_name = Some("member".into());
        assert!(matches!(
            native_retirement_cleanup(&attachment),
            Err(AdapterError::Rejected(message))
                if message == "native cleanup authority is invalid"
        ));
    }
}
