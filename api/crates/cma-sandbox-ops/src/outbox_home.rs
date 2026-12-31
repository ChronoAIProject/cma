//! Retained cleanup identity and ordering of the real provider absence calls.

use crate::home_retirement_rules::{cleanup_claim_retained, cleanup_members_retained};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use std::future::Future;

// formal: blocked — Compare the original typed Adapter requests and qualify the Claim and members through cleanup_claim_retained and cleanup_members_retained | outbox_home::cleanup_extension_keeps_the_original_claim_and_each_member
pub fn cleanup_extension(prior: &NativePoolCleanup, observed: &NativePoolCleanup) -> bool {
    let prior_claim = prior.claim.as_ref().map(|claim| {
        (
            claim.name.as_str(),
            claim.uid.as_str(),
            claim.sandbox_name.as_deref(),
        )
    });
    let observed_claim = observed.claim.as_ref().map(|claim| {
        (
            claim.name.as_str(),
            claim.uid.as_str(),
            claim.sandbox_name.as_deref(),
        )
    });
    let prior_members = prior
        .members
        .iter()
        .map(|member| {
            (
                member.name.as_str(),
                member.uid.as_str(),
                member.pvc_uid.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    let observed_members = observed
        .members
        .iter()
        .map(|member| {
            (
                member.name.as_str(),
                member.uid.as_str(),
                member.pvc_uid.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    observed.request == prior.request
        && cleanup_claim_retained(prior_claim, observed_claim)
        && cleanup_members_retained(&prior_members, &observed_members)
}

#[derive(Debug, PartialEq, Eq)]
pub enum HomeAbsenceError<E> {
    CustodyLost,
    Provider(E),
}

// formal: blocked — Await the provider's cleanup and optional volume absence in the established order, rechecking original custody between calls | outbox_home::native_cleanup_precedes_optional_volume_absence
pub async fn confirm_home_absence<E>(
    current: &(dyn Fn() -> bool + Send + Sync),
    cleanup: impl Future<Output = Result<(), E>>,
    attachment_absence: Option<impl Future<Output = Result<(), E>>>,
) -> Result<(), HomeAbsenceError<E>> {
    if !current() {
        return Err(HomeAbsenceError::CustodyLost);
    }
    cleanup.await.map_err(HomeAbsenceError::Provider)?;
    if !current() {
        return Err(HomeAbsenceError::CustodyLost);
    }
    if let Some(absence) = attachment_absence {
        absence.await.map_err(HomeAbsenceError::Provider)?;
    }
    if current() {
        Ok(())
    } else {
        Err(HomeAbsenceError::CustodyLost)
    }
}
