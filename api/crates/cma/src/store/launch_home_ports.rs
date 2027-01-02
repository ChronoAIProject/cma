//! Connect Launch aggregates and typed application errors to Usage.

use cma_usage::{
    home_room::HomeRoomReads,
    launch_home::{self, LaunchHomeError, LaunchHomeSource},
};
use layer2_core::{
    admission::AdmissionCeilings,
    trigger_domain::{Launch, LaunchStoreError, ResolvedResource},
    StoreError,
};
use mongodb::{bson::Document, ClientSession, Collection};

use super::schema::DOCUMENT_SCHEMA_VERSION;

#[path = "launch_home_capacity/room_ports.rs"]
mod room;
pub(in crate::store) use cma_usage::launch_home::{fence_key, receipt_key};
pub(in crate::store) use room::precheck_fresh_home;
pub(in crate::store) use room::ApplicationHomeRoom;
pub(super) use room::check as check_room;

pub(in crate::store) enum Error {
    Domain(LaunchStoreError),
    Driver(mongodb::error::Error),
}

// formal: blocked — Translate the driver and capacity errors from launch_home_reservation and launch_home_release. | launch_home_reservation_transfers_after_lowering_and_cancel_releases_once
fn launch_home_error(error: LaunchHomeError) -> Error {
    match error {
        LaunchHomeError::Capacity => Error::Domain(LaunchStoreError::GlobalCapacityReached),
        LaunchHomeError::Driver(error) => Error::Driver(error),
    }
}

// formal: blocked — Apply the verified pending_home_field decode to the original MongoDB count document and schema. | pending_launch_homes_block_ordinary_creates_and_transfer_once_after_lowering
pub(crate) fn pending_homes(document: Option<&Document>) -> Result<u64, StoreError> {
    launch_home::pending_homes(document, DOCUMENT_SCHEMA_VERSION)
}

// formal: blocked — Supply the original Launch resource tag and session to launch_home_reservation. | concurrent_launches_reserve_exactly_one_last_home_and_replay_once
pub(in crate::store) async fn reserve(
    admissions: &Collection<Document>,
    sandboxes: &Collection<Document>,
    deployment_limit: u16,
    ceilings: &Result<AdmissionCeilings, ()>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    launch_home::reserve(
        &HomeRoomReads {
            admissions,
            sandboxes,
            port: &room::ApplicationHomeRoom,
        },
        deployment_limit,
        ceilings,
        LaunchHomeSource {
            key: launch.id.as_str(),
            owner: &launch.owner,
            reused: matches!(launch.resolution.sandbox, ResolvedResource::Reused(_)),
        },
        DOCUMENT_SCHEMA_VERSION,
        session,
    )
    .await
    .map_err(launch_home_error)
}

// formal: blocked — Supply the actual Launch and MongoDB session to the proved launch_home_release rule. | launch_home_reservation_transfers_after_lowering_and_cancel_releases_once
pub(in crate::store) async fn release(
    admissions: &Collection<Document>,
    launch: &Launch,
    session: &mut ClientSession,
) -> Result<(), Error> {
    launch_home::release(
        admissions,
        LaunchHomeSource {
            key: launch.id.as_str(),
            owner: &launch.owner,
            reused: matches!(launch.resolution.sandbox, ResolvedResource::Reused(_)),
        },
        launch.state.is_terminal(),
        DOCUMENT_SCHEMA_VERSION,
        session,
    )
    .await
    .map_err(launch_home_error)
}

// formal: blocked — Use the original MongoDB shared fence for repairs and the launch_home_release path. | pending_launch_homes_block_ordinary_creates_and_transfer_once_after_lowering
pub(in crate::store) async fn fence(
    admissions: &Collection<Document>,
    session: &mut ClientSession,
) -> Result<(), Error> {
    launch_home::fence(admissions, DOCUMENT_SCHEMA_VERSION, session)
        .await
        .map_err(launch_home_error)
}
