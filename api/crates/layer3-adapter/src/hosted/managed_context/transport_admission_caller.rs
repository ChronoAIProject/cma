use super::transport::ToolTransport;
use super::*;
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedError, AdmittedOperation, AllocationPlan, IngressClass,
    IngressOwnershipPolicy, OwnedWork, SharedOwned,
};
use cma_sandbox_adapter::managed_context_admitted_transport::complete_owned;
use cma_sandbox_adapter::managed_context_transport::{select, ToolRoute};

pub(super) trait TransportAttachment: Sized {
    fn clone_admitted(&self, policy: &IngressOwnershipPolicy) -> Result<Self, AdmittedError>;
}

impl TransportAttachment for ToolTransport {
    fn clone_admitted(&self, policy: &IngressOwnershipPolicy) -> Result<Self, AdmittedError> {
        self.attach(
            |value| value.clone_admitted(policy),
            |value| value.clone_admitted(policy),
            |value| value.belongs_to(policy),
            |value| value.belongs_to(policy),
            || {
                AdmissionRefusal::InvalidPlan {
                    phase: "installed tool transport ownership",
                }
                .into()
            },
        )
    }
}

impl HostedContextRefresh {
    // formal: blocked — Prepare through the unique checked tool source under the original ownership boundary. | Ingress ownership, RwLock and asynchronous source | Forward the checked Access or Provider route to the matching owned source; preserve its owned result and refusal. | hosted::managed_context::transport_admission::tests::admitted_tool_binding_is_shared_through_installation_and_repeated_preparation
    pub(in crate::hosted) async fn prepare_transport_admitted(
        &self,
        session: &str,
        sequence: u64,
        origin: Option<&str>,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Option<ToolTransport>, AdmittedError> {
        self.require_owner(policy)?;
        let Some(origin) = origin else {
            return Ok(None);
        };
        let installed = self
            .0
            .installed_transport
            .read()
            .expect("transport state lock")
            .as_ref()
            .map(|value| value.clone_admitted(policy))
            .transpose()?;
        let result = match select(
            self.0
                .access
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            self.0
                .provider
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            installed.as_ref(),
        ) {
            Some(ToolRoute::Access((source, binding))) => complete(
                source.prepare_transport_admitted(binding, origin, session, sequence, policy),
                policy,
            )
            .await
            .and_then(|value| share(value, policy))
            .map(ToolTransport::AdmittedAccess),
            Some(ToolRoute::Provider((source, binding))) => complete(
                source.prepare_transport_admitted(binding, origin, session, sequence, policy),
                policy,
            )
            .await
            .and_then(|value| share(value, policy))
            .map(ToolTransport::AdmittedProvider),
            _ => Err(AdmittedError::Unsupported(
                "conversation has no unique tool transport authority",
            )),
        };
        result.map(Some).map_err(|error| {
            if matches!(error.as_adapter(), Some(AdapterError::Rejected(_))) {
                AdmittedError::Unsupported("retained tool transport authority refused maintenance")
            } else {
                error
            }
        })
    }

    // formal: blocked — Confirm the exact owned tool binding before installation. | Owned source confirmation and RwLock | Forward the checked source route to the matching admitted operation and install only its successful result. | hosted::managed_context::transport_admission::tests::admitted_tool_failures_keep_categories_and_never_install_unconfirmed_bindings
    pub(in crate::hosted) async fn confirm_transport_admitted(
        &self,
        transport: &ToolTransport,
        session: &str,
        sequence: u64,
        policy: &IngressOwnershipPolicy,
    ) -> Result<(), AdmittedError> {
        self.require_owner(policy)?;
        let installed = transport.clone_admitted(policy)?;
        let operation = match select(
            self.0
                .access
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            self.0
                .provider
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            Some(&installed),
        ) {
            Some(ToolRoute::Access((source, binding))) => {
                source.confirm_transport_admitted(binding, session, sequence, policy)
            }
            Some(ToolRoute::Provider((source, binding))) => {
                source.confirm_transport_admitted(binding, session, sequence, policy)
            }
            _ => {
                return Err(AdmittedError::Unavailable(
                    "tool confirmation source is unavailable",
                ))
            }
        };
        complete(operation, policy).await?;
        *self
            .0
            .installed_transport
            .write()
            .expect("transport state lock") = Some(installed);
        Ok(())
    }
}

async fn complete<T>(
    operation: Result<AdmittedOperation<'_, T>, AdmittedError>,
    policy: &IngressOwnershipPolicy,
) -> Result<OwnedWork<T>, AdmittedError> {
    complete_owned(
        operation,
        |source| source.belongs_to(policy),
        |value| value.belongs_to(policy),
        || {
            AdmissionRefusal::InvalidPlan {
                phase: "tool source ownership",
            }
            .into()
        },
        || {
            AdmissionRefusal::InvalidPlan {
                phase: "tool result ownership",
            }
            .into()
        },
    )
    .await
}

fn share<T>(
    value: OwnedWork<T>,
    policy: &IngressOwnershipPolicy,
) -> Result<SharedOwned<T>, AdmittedError> {
    value
        .work_scope()
        .expect("admitted tool binding")
        .admit_extra(
            policy,
            IngressClass::Data,
            AllocationPlan::checked(
                "retained tool binding owner",
                &cma_sandbox_adapter::managed_context_admitted_transport::retained_layout::<T>(),
            )?,
        )?;
    Ok(value.into_shared_admitted()?)
}

#[cfg(test)]
#[path = "transport_admission_tests.rs"]
pub(in crate::hosted) mod tests;
