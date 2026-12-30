//! Order the retained image update's forward permit and provider effects.

use std::future::Future;

use super::image_update_rules::{original_stop, start_target, OriginalStop, StartTarget};

/// Read server permits and stop evidence for the target and original pinned by admission.
pub trait ImageUpdateTargetPort: Sync {
    type Permit: Send;
    type StoppedProvider;
    type Boot: Send;
    type Error: Send;

    fn read_start_target(
        &self,
    ) -> impl Future<Output = Result<Option<Self::Permit>, Self::Error>> + Send;

    fn read_original_stop(&self) -> Result<Option<Self::StoppedProvider>, Self::Error>;

    fn suspend_original(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn reserve_start_target(
        &self,
    ) -> impl Future<Output = Result<Self::Permit, Self::Error>> + Send;

    fn boot_target(
        &self,
        permit: Self::Permit,
    ) -> impl Future<Output = Result<Self::Boot, Self::Error>> + Send;
}

// formal: blocked — The async trait awaits permit and provider effects in the order selected by start_target and original_stop. | fenced_timeout::image_update::boot_uses_the_retained_permit_or_confirms_original_stop
pub async fn execute_image_update_target<P: ImageUpdateTargetPort>(
    port: &P,
) -> Result<P::Boot, P::Error> {
    let permit = match start_target(port.read_start_target().await)? {
        StartTarget::Replay(permit) => permit,
        StartTarget::ReadOriginalStop => {
            if let OriginalStop::SuspendThenReserve = original_stop(port.read_original_stop())? {
                port.suspend_original().await?;
            }
            port.reserve_start_target().await?
        }
    };
    port.boot_target(permit).await
}
