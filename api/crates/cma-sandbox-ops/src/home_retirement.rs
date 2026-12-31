//! Original Home cleanup planning under the retained allocation identity.

use crate::home_retirement_rules::{cleanup_claim_matches, cleanup_member_matches};
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};
use layer3_adapter::{AdapterError, HomeVolumeAttachment};

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: blocked — Construct the allocation's original provider cleanup record and invoke its existing validation | home_retirement::cleanup_keeps_original_claim_and_member
pub fn native_retirement_cleanup(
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

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: blocked — Merge the retained adapter records without changing unobserved members; proved Claim and member identity checks precede replacement of fields | home_retirement::combine_refuses_replaced_authority
pub fn combine_retirement_cleanup(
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
        if !cleanup_claim_matches(
            &original.name,
            &original.uid,
            original.sandbox_name.as_deref(),
            &claim.name,
            &claim.uid,
            claim.sandbox_name.as_deref(),
        ) {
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
            if !cleanup_member_matches(
                &member.uid,
                member.pvc_uid.as_deref(),
                &recorded.uid,
                recorded.pvc_uid.as_deref(),
            ) {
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
