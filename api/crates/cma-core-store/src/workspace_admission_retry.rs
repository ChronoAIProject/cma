use layer2_core::sandbox::store::SandboxStoreError;
use std::time::Duration;

pub mod rules;

// formal: core — Sleep according to the existing attempt schedule. | Tokio clock | Only a scheduled delay produces a sleep on the current task. | workspace_admission_retry::rules::admission_retry_delay
pub async fn retry_delay(attempt: usize) {
    if let Some(millis) = rules::admission_retry_delay(attempt) {
        tokio::time::sleep(Duration::from_millis(millis)).await;
    }
}

// formal: core — Report the exhausted operation and its last driver detail. | Rust string formatting | Borrow the observed text unchanged and render the fixed Unavailable message. | workspace_admission_retry::rules::admission_retry_detail
pub fn exhausted(operation: &str, last: Option<String>) -> SandboxStoreError {
    let detail = rules::admission_retry_detail(last.as_deref());
    SandboxStoreError::Unavailable(format!("{operation} exhausted its retry budget: {detail}"))
}

pub enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    Retry(mongodb::error::Error),
}
