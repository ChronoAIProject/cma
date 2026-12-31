use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex, Weak},
};

use cma_runtime_wire::{
    home_volume::HomeVolumeMode, runtime::RuntimeHandle, runtime_status::RuntimeStatus,
};
use cma_sandbox_contract::{
    native_authority::ClaimField,
    runtime::{RuntimeInspection, RuntimeObservation},
};
use futures_util::future::BoxFuture;
use tokio::sync::Mutex as AsyncMutex;

use super::{
    hydration_policy::{hydration_publication_allowed, keep_publication_fence},
    runtime_status_policy::AdoptedRuntimeFields,
};

use super::context_policy::{
    context_refresh_home, generic_inspection_path, native_inspection_home, native_inspection_path,
    GenericInspectionPath, NativeInspectionPath,
};

pub type RuntimePublications = Mutex<BTreeMap<RuntimeHandle, Weak<AsyncMutex<()>>>>;

// formal: blocked — Hold the same runtime fence during hydration and publish state through the provider callback. | Tokio and standard Mutex, weak references and provider authority | The checked hydration_publication_allowed rule sees the actual locked state and complete retained Home before provider publication. | hosted_hydration::provider_publishes_under_the_original_state_lock
pub async fn publish_runtime_hydration<Context, State, Hydration, E>(
    handle: &RuntimeHandle,
    fences: &RuntimePublications,
    states: &AsyncMutex<BTreeMap<RuntimeHandle, State>>,
    context: &Context,
    hydrate: impl Future<Output = Result<Hydration, E>>,
    candidate: impl FnOnce(&Hydration) -> Result<State, E>,
    fields: impl for<'a> Fn(&'a State) -> (AdoptedRuntimeFields<'a>, Vec<ClaimField<'a>>),
    publish: impl for<'a> FnOnce(
        &'a Context,
        &'a Hydration,
        &'a mut (dyn FnMut() + Send),
    ) -> BoxFuture<'a, Result<(), E>>,
    superseded: impl FnOnce() -> E,
) -> Result<(), E>
where
    State: Clone + Send,
{
    let fence = {
        let mut fences = fences.lock().unwrap();
        fences.retain(|_, fence| keep_publication_fence(fence.strong_count()));
        let fence = fences
            .get(handle)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| Arc::new(AsyncMutex::new(())));
        fences.insert(handle.clone(), Arc::downgrade(&fence));
        fence
    };
    let _publication = fence.lock().await;
    let hydration = hydrate.await?;
    let candidate = candidate(&hydration)?;
    let mut states = states.lock().await;
    let admitted = {
        let current = states.get(handle).map(&fields);
        let (candidate, home) = fields(&candidate);
        hydration_publication_allowed(
            (candidate, &home),
            current
                .as_ref()
                .map(|(held, home)| (*held, home.as_slice())),
        )
    };
    if !admitted {
        return Err(superseded());
    }
    publish(context, &hydration, &mut move || {
        states.insert(handle.clone(), candidate.clone());
    })
    .await
}

type Observation = RuntimeObservation<RuntimeHandle>;
type Inspection = RuntimeInspection<RuntimeHandle, RuntimeStatus>;

// formal: blocked — Inspect the original native runtime or use its original fallback. | Hosted provider observations, admission wait, and retained runtime state | The checked Home layout selects native inspection. An absent native reply is the only route to its consolidated fallback. Ordinary adoption reads status only for a retained Home. | hosted_context::inspection_preserves_native_admission_and_fallback_order
pub async fn inspect_context<Context, Home, Prepared, E>(
    context: &Context,
    home: Option<(&Home, HomeVolumeMode)>,
    observe_native: impl for<'a> FnOnce(
        &'a Context,
        &'a Home,
    ) -> BoxFuture<'a, Result<(Prepared, Option<Inspection>), E>>,
    finish_native: impl for<'a> FnOnce(
        &'a Context,
        &'a Home,
        Prepared,
        Inspection,
    ) -> BoxFuture<'a, Result<Inspection, E>>,
    consolidated: impl FnOnce(&Context) -> bool,
    consolidated_fallback: impl for<'a> FnOnce(
        &'a Context,
        Prepared,
    ) -> BoxFuture<'a, Result<Option<Inspection>, E>>,
    adopt: impl for<'a> FnOnce(&'a Context) -> BoxFuture<'a, Result<Option<Observation>, E>>,
    read_status: impl for<'a> FnOnce(&'a Context) -> BoxFuture<'a, Result<RuntimeStatus, E>>,
) -> Result<Option<Inspection>, E> {
    if let Some(native_home) = native_inspection_home(
        home.map(|(home, mode)| (home, super::attachment_upload::home_mode(mode))),
    ) {
        let (prepared, observation) = observe_native(context, native_home).await?;
        let consolidate = observation.is_none() && consolidated(context);
        match native_inspection_path(observation, prepared, consolidate) {
            NativeInspectionPath::Observed(inspection, prepared) => {
                return finish_native(context, native_home, prepared, inspection)
                    .await
                    .map(Some);
            }
            NativeInspectionPath::Consolidated(prepared) => {
                return consolidated_fallback(context, prepared).await;
            }
            NativeInspectionPath::Generic => {}
        }
    }
    let (observation, status) = match generic_inspection_path(adopt(context).await?, home) {
        GenericInspectionPath::Missing => return Ok(None),
        GenericInspectionPath::WithoutStatus(observation) => (observation, None),
        GenericInspectionPath::WithStatus(observation) => {
            (observation, Some(read_status(context).await?))
        }
    };
    Ok(Some(Inspection {
        observation,
        status,
    }))
}

// formal: core — Select the original retained full Home through the Wire layout conversion. | hosted::context_policy::context_refresh_home
pub fn refresh_home<Home>(home: Option<(Home, HomeVolumeMode)>) -> Option<Home> {
    context_refresh_home(home.map(|(home, mode)| (home, super::attachment_upload::home_mode(mode))))
}
