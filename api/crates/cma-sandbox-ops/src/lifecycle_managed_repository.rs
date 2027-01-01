//! Publish the confirmed repository pin before returning its request update.

use crate::lifecycle_managed_repository_rules::{
    lifecycle_managed_repository_publication, LifecycleRepositoryConnection,
    LifecycleRepositoryPinAction, LifecycleRepositoryProof, LifecycleRepositoryPublication,
};
use std::future::Future;

// formal: blocked — Persist a new verified repository selection before returning it for application. A retained selection bypasses the pin write. | lifecycle Store | lifecycle_managed_repository_publication | lifecycle_validation::managed_repository_publication_orders_pin_before_apply
pub async fn publish_managed_repository<'a, Pin, Error, Persist>(
    proof: LifecycleRepositoryProof<'a>,
    retained: Option<LifecycleRepositoryConnection<'a>>,
    task: bool,
    desktop: bool,
    persist: impl FnOnce(Vec<u8>, LifecycleRepositoryConnection<'a>) -> Persist,
) -> Result<Option<(LifecycleRepositoryPublication<'a>, Option<Pin>)>, Error>
where
    Persist: Future<Output = Result<Pin, Error>>,
{
    let Some(publication) =
        lifecycle_managed_repository_publication(proof, retained, task, desktop)
    else {
        return Ok(None);
    };
    let recorded = match publication.binding {
        LifecycleRepositoryPinAction::Record(binding) => {
            Some(persist(publication.commit.clone(), binding).await?)
        }
        LifecycleRepositoryPinAction::Keep(_) => None,
    };
    Ok(Some((publication, recorded)))
}
