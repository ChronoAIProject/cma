//! Publish the confirmed repository pin before returning its request update.

use crate::lifecycle_managed_repository_rules::{
    lifecycle_managed_repository_publication, LifecycleRepositoryConnection,
    LifecycleRepositoryPinAction, LifecycleRepositoryProof, LifecycleRepositoryPublication,
};
use crate::lifecycle_managed_repository_rules::{
    lifecycle_managed_verification, LifecycleManagedCredential, LifecycleManagedRepositoryRequest,
    LifecycleManagedVerification,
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

// formal: blocked — Read the admitted repository from the original broker only after retained authority and image qualification. | broker async read | lifecycle_managed_verification | lifecycle_validation::managed_repository_broker_reads_only_admitted_authority
pub async fn verify_managed_repository<'a, Observation, Read>(
    request: LifecycleManagedRepositoryRequest<'a>,
    retained: Option<LifecycleManagedCredential<'a>>,
    configured: Option<(&'a str, &[&'a str])>,
    requested_image: Option<&'a str>,
    broker: Option<impl FnOnce(Option<&'a str>) -> Read>,
) -> LifecycleManagedRead<'a, Observation>
where
    Read: Future<Output = Observation>,
{
    match lifecycle_managed_verification(request, retained, configured, requested_image) {
        LifecycleManagedVerification::AuthorityConflict => LifecycleManagedRead::AuthorityConflict,
        LifecycleManagedVerification::VerificationUnavailable => {
            LifecycleManagedRead::VerificationUnavailable
        }
        LifecycleManagedVerification::RuntimeUnsupported => {
            LifecycleManagedRead::RuntimeUnsupported
        }
        LifecycleManagedVerification::Observe {
            image,
            selected_connection,
        } => {
            let Some(broker) = broker else {
                return LifecycleManagedRead::VerificationUnavailable;
            };
            let observation = broker(selected_connection).await;
            LifecycleManagedRead::Observed { image, observation }
        }
    }
}

pub enum LifecycleManagedRead<'a, Observation> {
    AuthorityConflict,
    VerificationUnavailable,
    RuntimeUnsupported,
    Observed {
        image: &'a str,
        observation: Observation,
    },
}
