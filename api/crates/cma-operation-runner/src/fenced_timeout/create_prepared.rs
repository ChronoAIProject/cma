//! Run the admitted prepared Create without changing the effect identity.

use std::future::Future;

use super::{
    create_prepared_rules::{
        prepared_parent_runtime_matches, require_prepared_lineage, PreparedParentRuntime,
    },
    Confirmed, Outcome,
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

// formal: core — Require the initial lineage before starting provider or issuer work. After both store rereads, apply prepared_parent_runtime_matches before interpreting the held read. | fenced_timeout::create_prepared_rules::require_prepared_lineage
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
    if !prepared_parent_runtime_matches(port.runtime(&parent), port.runtime(&current)) {
        return Err(port.retry());
    }

    port.confirm_lineage(&parent, &current, &lineage, held?)?;
    let receipt = port
        .prepare_resources(current, lineage, &inspection, material)
        .await?;
    port.resources_confirmed();
    Ok(receipt)
}

// formal: blocked — The async store write returns Confirmed. Confirmed::resolve selects precisely the Applied and Replayed results that authorize the async Agent wake. | fenced_timeout::prepared_create::wakes_agents_only_after_confirmed_publication
pub async fn publish_prepared<Error>(
    publish: impl Future<Output = Result<Confirmed<()>, Error>>,
    wake: impl AsyncFnOnce(),
) -> Result<Confirmed<()>, Error> {
    let result = publish.await?;
    if result.resolve(Outcome::Published) == Outcome::Published {
        wake().await;
    }
    Ok(result)
}
