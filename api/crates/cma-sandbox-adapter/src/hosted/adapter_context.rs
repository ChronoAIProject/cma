use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex, Weak},
};

use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::native_authority::ClaimField;
use futures_util::future::BoxFuture;
use tokio::sync::Mutex as AsyncMutex;

use super::{
    hydration_policy::{hydration_publication_allowed, keep_publication_fence},
    runtime_status_policy::AdoptedRuntimeFields,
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
