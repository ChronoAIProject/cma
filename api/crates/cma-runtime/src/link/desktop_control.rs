use super::{runtime_failure, Supervisor};
use crate::desktop_process::DesktopState;
use axum::{extract::State, response::Response, Json};
use cma_runtime_wire::desktop_ownership::wire::{
    DesktopChallengeRequest, DesktopConfirmation, DESKTOP_STATE_HEADER, DESKTOP_STATE_STARTING,
};
use cma_runtime_wire::desktop_ownership::DesktopOwnership;
use std::sync::Arc;

fn capacity(supervisor: &Supervisor) -> crate::failure::Result<tokio::sync::OwnedSemaphorePermit> {
    supervisor
        .desktop_ownership
        .controls
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            crate::failure::RuntimeError::unavailable(
                "desktop_control_busy",
                "desktop control capacity is exhausted",
            )
        })
}

pub(super) async fn challenge(
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<DesktopChallengeRequest>,
) -> Result<Json<cma_runtime_wire::desktop_ownership::DesktopOwnershipChallenge>, Response> {
    let _permit = capacity(&supervisor).map_err(runtime_failure)?;
    // A new viewer would acquire its durable claim after this challenge.
    // Refuse or defer before issuing a challenge whenever the display is not
    // ready so retries cannot acquire an exclusive claim against a starting,
    // failed, or unprovisioned desktop.
    if request.previous.is_none() {
        match supervisor.desktop_state() {
            Some(DesktopState::Ready) => {}
            Some(DesktopState::Starting | DesktopState::Restarting) => {
                let mut response = super::desktop::unavailable(true);
                response.headers_mut().insert(
                    DESKTOP_STATE_HEADER,
                    axum::http::HeaderValue::from_static(DESKTOP_STATE_STARTING),
                );
                return Err(response);
            }
            Some(DesktopState::Failed) => {
                return Err(super::desktop::unavailable(false));
            }
            None => {
                return Err(super::protocol_failure(
                    axum::http::StatusCode::NOT_FOUND,
                    "desktop_unavailable",
                    "this Sandbox was not provisioned with a desktop machine",
                    false,
                ));
            }
        }
    }
    supervisor
        .desktop_ownership
        .challenge(request)
        .map(Json)
        .map_err(runtime_failure)
}

pub(super) async fn confirm(
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<DesktopConfirmation>,
) -> Result<Json<cma_runtime_wire::desktop_ownership::wire::DesktopAcknowledgement>, Response> {
    let _permit = capacity(&supervisor).map_err(runtime_failure)?;
    supervisor
        .desktop_ownership
        .confirm(request)
        .await
        .map(Json)
        .map_err(runtime_failure)
}

pub(super) async fn revoke(
    State(supervisor): State<Arc<Supervisor>>,
    Json(request): Json<DesktopOwnership>,
) -> Result<Json<cma_runtime_wire::desktop_ownership::wire::DesktopAcknowledgement>, Response> {
    let _permit = capacity(&supervisor).map_err(runtime_failure)?;
    supervisor
        .desktop_ownership
        .revoke(request)
        .await
        .map(Json)
        .map_err(runtime_failure)
}
