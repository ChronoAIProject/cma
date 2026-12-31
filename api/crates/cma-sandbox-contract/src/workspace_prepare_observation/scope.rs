use std::{cell::Cell, future::Future};

use super::{
    initialization_plan, observation_for, InitializationPlan, Observation, ObservationEvent,
};

tokio::task_local! {
    static OBSERVATION: Cell<Option<Observation>>;
    static INITIALIZING: ();
}

/// Wrap the transport call to the dedicated Workspace initialization route.
// formal: core — Attach the initialization marker only while an observation scope is active. | Tokio task-local observation | Read scope presence and await the same future once with its proved marker plan. | workspace_prepare_observation::initialization_plan
pub async fn initialize_rpc<T>(work: impl Future<Output = T>) -> T {
    match initialization_plan(OBSERVATION.try_with(|_| ()).is_ok()) {
        InitializationPlan::MarkTransport => INITIALIZING.scope((), work).await,
        InitializationPlan::Direct => work.await,
    }
}

// formal: core — Record only transport failures within initialization. | Tokio task-local observation | Observe the active initialization marker and dispatch its exact event. | workspace_prepare_observation::observation_for
pub fn native_transport() {
    record(ObservationEvent::NativeTransport {
        initializing: INITIALIZING.try_with(|_| ()).is_ok(),
    });
}

// formal: core — Record the fixed runtime inspection failure. | Tokio task-local observation | Write the proved observation for the fixed inspection event. | workspace_prepare_observation::observation_for
pub fn inspection() {
    record(ObservationEvent::Inspection);
}

// formal: no decision — Return the caller's result and take its last observation from the scoped cell.
pub async fn observe<T>(work: impl Future<Output = T>) -> (T, Option<Observation>) {
    OBSERVATION
        .scope(Cell::new(None), async {
            let result = work.await;
            (result, OBSERVATION.with(Cell::take))
        })
        .await
}

// formal: core — Write only the proved observation to an active task-local cell. | Tokio task-local observation | Execute the plan by replacing the cell only when it specifies a record. | workspace_prepare_observation::observation_for
fn record(event: ObservationEvent) {
    if let Some(observation) = observation_for(event) {
        let _ = OBSERVATION.try_with(|slot| slot.set(Some(observation)));
    }
}

// formal: core — Record the fixed receipt validation failure. | Tokio task-local observation | Write the proved observation for the fixed invalid receipt event. | workspace_prepare_observation::observation_for
pub fn invalid_receipt() {
    record(ObservationEvent::InvalidReceipt);
}
