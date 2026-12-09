//! Admission dependency selected when an HTTP handler is composed.
use crate::ingress::{
    launch::{LaunchOutcome, LaunchRequest},
    routed::VerifiedIngress,
    IngressState,
};
use std::future::Future;
use tokio::sync::OwnedSemaphorePermit;

pub trait Admission: Send + Sync + 'static {
    type Captured: Send + 'static;

    fn capture(
        state: &IngressState,
        request: &LaunchRequest,
        body: &[u8],
        attributes_signed: bool,
    ) -> Option<Self::Captured>;

    fn launch(
        state: &IngressState,
        request: LaunchRequest,
        source: Option<Self::Captured>,
        hold: OwnedSemaphorePermit,
    ) -> impl Future<Output = (LaunchOutcome, Option<OwnedSemaphorePermit>)> + Send;
}

pub struct Durable;

impl Admission for Durable {
    type Captured = VerifiedIngress;

    fn capture(
        state: &IngressState,
        request: &LaunchRequest,
        body: &[u8],
        attributes_signed: bool,
    ) -> Option<VerifiedIngress> {
        state.capture_routed(request, body, attributes_signed)
    }

    fn launch(
        state: &IngressState,
        request: LaunchRequest,
        source: Option<VerifiedIngress>,
        hold: OwnedSemaphorePermit,
    ) -> impl Future<Output = (LaunchOutcome, Option<OwnedSemaphorePermit>)> + Send {
        state.launch_verified_with_remaining_permit(request, source, hold)
    }
}
