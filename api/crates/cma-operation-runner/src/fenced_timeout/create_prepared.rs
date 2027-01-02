//! Run the admitted prepared Create without changing the effect identity.

use std::future::Future;

use super::{
    Confirmed,
    create_prepared_rules::{
        PreparedParentRuntime, PreparedRereadError, prepared_publication_wakes,
        require_prepared_lineage, settle_prepared_reread,
    },
};

/// Effects of one prepared Create. Its stores and provider remain with the caller.
pub trait PreparedCreatePort: Sync {
    type Parent: Send + Sync;
    type Lineage: Send + Sync;
    type Inspection: Send + Sync;
    type Material: Send;
    type IssuanceError: Send;
    type Receipt: Send;
    type Error: Send;

    fn parent(&self) -> impl Future<Output = Result<Self::Parent, Self::Error>> + Send;
    fn owned(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Option<Self::Lineage>, Self::Error>> + Send;
    fn missing_preparation(&self) -> Self::Error;
    fn prepare_inspection(&self, parent: &Self::Parent) -> Result<Self::Inspection, Self::Error>;
    fn inspect(
        &self,
        parent: &Self::Parent,
        request: &Self::Inspection,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn mint(
        &self,
        parent: &Self::Parent,
    ) -> impl Future<Output = Result<Self::Material, Self::IssuanceError>> + Send;
    fn settle(
        &self,
        inspected: Result<(), Self::Error>,
        material: Result<Self::Material, Self::IssuanceError>,
    ) -> impl Future<Output = Result<Self::Material, Self::Error>> + Send;
    fn runtime<'a>(&self, parent: &'a Self::Parent) -> PreparedParentRuntime<'a>;
    fn retry(&self) -> Self::Error;
    fn confirm_lineage(
        &self,
        parent: &Self::Parent,
        current: &Self::Parent,
        lineage: &Self::Lineage,
        held: Option<Self::Lineage>,
    ) -> Result<(), Self::Error>;
    fn prepare_resources(
        &self,
        current: Self::Parent,
        lineage: Self::Lineage,
        inspection: &Self::Inspection,
        material: Self::Material,
    ) -> impl Future<Output = Result<Self::Receipt, Self::Error>> + Send;
    fn runtime_ready(&mut self);
    fn resources_confirmed(&mut self);
}

// formal: blocked — Execute the ordered Prepared Create reads and effects. | async ports | The initial-lineage and reread rules preserve refusal precedence; the typed caller confirms retained custody before preparation. | fenced_timeout::prepared_create::requires_initial_lineage_before_provider_or_issuer_work, fenced_timeout::prepared_create::joins_observations_before_dispatch
pub async fn execute_prepared<P: PreparedCreatePort>(port: &mut P) -> Result<P::Receipt, P::Error> {
    let parent = port.parent().await?;
    let lineage = require_prepared_lineage(port.owned(&parent).await?)
        .map_err(|_| port.missing_preparation())?;
    let inspection = port.prepare_inspection(&parent)?;
    let (observed, material) = tokio::join!(port.inspect(&parent, &inspection), port.mint(&parent));
    let material = port.settle(observed, material).await?;
    port.runtime_ready();

    let (current, held) = tokio::join!(port.parent(), port.owned(&parent));
    let current = current?;
    let held = match settle_prepared_reread(port.runtime(&parent), port.runtime(&current), held) {
        Ok(held) => held,
        Err(PreparedRereadError::ChangedParent) => return Err(port.retry()),
        Err(PreparedRereadError::HeldRead(error)) => return Err(error),
    };

    port.confirm_lineage(&parent, &current, &lineage, held)?;
    let receipt = port
        .prepare_resources(current, lineage, &inspection, material)
        .await?;
    port.resources_confirmed();
    Ok(receipt)
}

// formal: blocked — Await the Store and wake Agents only on the result of prepared_publication_wakes. | async Store and wake ports | The pure confirmation rule selects the wake. | fenced_timeout::prepared_create::wakes_agents_only_after_confirmed_publication
pub async fn publish_prepared<Error>(
    publish: impl Future<Output = Result<Confirmed<()>, Error>>,
    wake: impl AsyncFnOnce(),
) -> Result<Confirmed<()>, Error> {
    let result = publish.await?;
    if prepared_publication_wakes(result) {
        wake().await;
    }
    Ok(result)
}
