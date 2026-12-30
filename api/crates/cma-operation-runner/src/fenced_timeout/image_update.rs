//! Order the retained image update's forward permit and provider effects.

use std::future::Future;

use super::image_update_rules::{
    original_stop, start_target, target_stop, OriginalStop, StartTarget, TargetStop,
};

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

/// Source selected after the failed target launch has been fenced.
#[derive(Debug, PartialEq, Eq)]
pub enum StoppedSource<P> {
    Original { closed_launch: Option<P> },
    Target { closed_launch: P },
}

/// A port bound to the admitted operation, its original source and target.
pub trait TargetStopPort: Sync {
    type Permit: Send;
    type ObservationError: Send;
    type Error: Send;

    fn close_target_launch(
        &self,
    ) -> impl Future<Output = Result<Option<Self::Permit>, Self::Error>> + Send;

    fn verify_original_stopped(
        &self,
    ) -> impl Future<Output = Result<(), Self::ObservationError>> + Send;

    fn stop_target(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn stop_original(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

// formal: blocked — The async port fences the launch and awaits provider stop, then target_stop selects the original or target route with the exact retained permit. | fenced_timeout::image_update::target_finality_follows_the_launch_closure_and_source_stop
pub async fn stop_before_anchor<P: TargetStopPort>(
    port: &P,
) -> Result<StoppedSource<P::Permit>, P::Error> {
    let closed = port.close_target_launch().await?;
    let observed = port.verify_original_stopped().await;
    match target_stop(closed, observed) {
        TargetStop::OriginalAlreadyStopped { closed_launch } => {
            Ok(StoppedSource::Original { closed_launch })
        }
        TargetStop::StopTarget { closed_launch } => {
            port.stop_target().await?;
            Ok(StoppedSource::Target { closed_launch })
        }
        TargetStop::StopOriginal => {
            port.stop_original().await?;
            Ok(StoppedSource::Original {
                closed_launch: None,
            })
        }
    }
}
