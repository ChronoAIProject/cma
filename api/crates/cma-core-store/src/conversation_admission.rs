//! Plan admission of stored conversation mutations and their authority checks.

use std::future::Future;

use layer2_core::sandbox::store::SandboxStoreError;

pub mod rules;

use rules::CommitAdmission;

// formal: core — Record the authorization refusal before abort, or only abort a prompt with an unrenewed lease. | conversation_admission::rules::commit_admission
pub async fn enforce<F: Future<Output = ()>>(
    plan: CommitAdmission,
    record_authorization: impl FnOnce(),
    abort: impl FnOnce() -> F,
) -> Result<(), SandboxStoreError> {
    match plan {
        CommitAdmission::Proceed => Ok(()),
        CommitAdmission::RefuseAuthorization => {
            record_authorization();
            abort().await;
            Err(SandboxStoreError::Conflict)
        }
        CommitAdmission::RequireRenewal => {
            abort().await;
            Err(SandboxStoreError::Unavailable(
                "prompt dispatch requires a renewed lease".into(),
            ))
        }
    }
}
