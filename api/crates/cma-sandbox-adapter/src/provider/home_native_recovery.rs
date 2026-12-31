//! Recover an adopted native disk when publication of its attachment was lost.
//! The PVC carries its original claim/Sandbox/PVC UIDs even after claim deletion.
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::ListParams, Api, ResourceExt};

use super::home_native_recovery_policy::{
    native_home_recovery_claim, native_home_recovery_label, native_home_recovery_page,
    NativeHomeRecoveryPage, NATIVE_HOME_RECOVERY_PAGES,
};
use crate::NATIVE_HOME_ANNOTATION;

pub const NATIVE_HOME_REQUEST_LABEL: &str = "cma/home-request";

#[derive(Debug)]
pub enum NativeHomeRecoveryError<E> {
    List(kube::Error),
    Claim(E),
    Rejected(&'static str),
    Unavailable(&'static str),
}

// formal: core — Accept a unique validated claim only after the checked inventory completes. | provider::home_native_recovery_policy::native_home_recovery_page
pub async fn recover_native_claim<E>(
    claims: &Api<PersistentVolumeClaim>,
    controller: &str,
    request_digest: &str,
    mut validate_claim: impl FnMut(&PersistentVolumeClaim) -> Result<(), E>,
) -> Result<Option<PersistentVolumeClaim>, NativeHomeRecoveryError<E>> {
    let expected_label = native_home_recovery_label(request_digest.as_bytes())
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .ok_or(NativeHomeRecoveryError::Rejected(
            "native home recovery request digest is invalid",
        ))?;
    let mut params = ListParams::default().limit(200).labels(&format!(
        "cma/home-managed-by={controller},{NATIVE_HOME_REQUEST_LABEL}={expected_label}"
    ));
    let mut seen = Vec::new();
    let mut remaining = NATIVE_HOME_RECOVERY_PAGES;
    let mut found = None;
    loop {
        let page = claims
            .list(&params)
            .await
            .map_err(NativeHomeRecoveryError::List)?;
        for claim in page.items {
            validate_claim(&claim).map_err(NativeHomeRecoveryError::Claim)?;
            if !native_home_recovery_claim(
                found.as_ref(),
                claim
                    .annotations()
                    .get(NATIVE_HOME_ANNOTATION)
                    .map(String::as_str),
                expected_label,
                claim
                    .labels()
                    .get(NATIVE_HOME_REQUEST_LABEL)
                    .map(String::as_str),
            ) {
                return Err(NativeHomeRecoveryError::Rejected(
                    "native home recovery has conflicting allocation records",
                ));
            }
            found = Some(claim);
        }
        match native_home_recovery_page(page.metadata.continue_.as_deref(), &seen, remaining) {
            NativeHomeRecoveryPage::Complete => return Ok(found),
            NativeHomeRecoveryPage::Repeated => {
                return Err(NativeHomeRecoveryError::Rejected(
                    "native home recovery inventory did not advance",
                ));
            }
            NativeHomeRecoveryPage::Limit => {
                return Err(NativeHomeRecoveryError::Unavailable(
                    "native home recovery inventory exceeds its bound",
                ));
            }
            NativeHomeRecoveryPage::Next {
                cursor,
                remaining: next,
            } => {
                params = params.continue_token(cursor);
                seen.push(cursor.to_owned());
                remaining = next;
            }
        }
    }
}
