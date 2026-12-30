//! Retained cleanup identity and ordering of the real provider absence calls.

use crate::home_retirement_rules::{cleanup_claim_matches, cleanup_member_matches};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use std::future::Future;

// formal: blocked — Adapter request and cleanup record equality, using exact proved claim and member comparisons and collection lookup | outbox_home::cleanup_extension_keeps_the_original_claim_and_each_member
pub fn cleanup_extension(prior: &NativePoolCleanup, observed: &NativePoolCleanup) -> bool {
    let replaced_claim = prior.claim.as_ref().is_some_and(|prior| {
        observed.claim.as_ref().is_none_or(|observed| {
            !cleanup_claim_matches(
                &prior.name,
                &prior.uid,
                prior.sandbox_name.as_deref(),
                &observed.name,
                &observed.uid,
                observed.sandbox_name.as_deref(),
            )
        })
    });
    let lost_member = prior.members.iter().any(|prior| {
        !observed.members.iter().any(|observed| {
            prior.name == observed.name
                && cleanup_member_matches(
                    &prior.uid,
                    prior.pvc_uid.as_deref(),
                    &observed.uid,
                    observed.pvc_uid.as_deref(),
                )
        })
    });
    observed.request == prior.request && !replaced_claim && !lost_member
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
