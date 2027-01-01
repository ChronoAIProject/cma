use super::{Binding, HostedContextRefresh, HostedShared, Shared};
use crate::hosted::live::source_ownership::HostedOwned;
use crate::hosted::live::{
    acp::ingress::typed::Shape, HostedAccessToolBinding, HostedAccessToolSource, HostedBackend,
    HostedProviderToolBinding, HostedProviderToolSource,
};
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AllocationPlan, IngressClass, IngressOwnershipPolicy,
    SharedOwned,
};
use crate::{AdapterError, RuntimeHandle};
use crate::managed_context_binding::{
    binding_owned, instructions_path, relative_home,
};

pub(super) type Initial<T> =
    crate::managed_context_binding::Initial<T, SharedOwned<T>>;

type Access = (
    HostedOwned<dyn HostedAccessToolSource>,
    SharedOwned<HostedAccessToolBinding>,
);
type Provider = (
    HostedOwned<dyn HostedProviderToolSource>,
    SharedOwned<HostedProviderToolBinding>,
);

pub(in crate::hosted::live) struct ContextSources {
    pub(in crate::hosted::live) backend: HostedOwned<dyn HostedBackend>,
    pub(in crate::hosted::live) access: Option<Access>,
    pub(in crate::hosted::live) provider: Option<Provider>,
}

pub(in crate::hosted::live) type ContextInput<'a> =
    crate::managed_context_binding::ContextInput<'a, RuntimeHandle>;

// formal: no decision — Construct the original fixed binding ownership refusal.
fn invalid() -> AdmissionRefusal {
    AdmissionRefusal::InvalidPlan {
        phase: "context binding ownership",
    }
}

impl HostedContextRefresh {
    /// Borrowed originals keep their upstream owner; sources and optional
    /// bindings must already own all their storage under this attachment.
    #[allow(
        dead_code,
        reason = "admitted construction is supplied by the transport package"
    )]
    // formal: blocked — Retain the original context identity and exact admitted tool sources. | Counted allocation and provider field/JSON validation | Check ownership before validating and sizing the original binding and transferring its source owners. | hosted::live::managed_context::binding_membership_tests::context_rejects_foreign_optional_source_and_binding_owners
    pub(in crate::hosted::live) fn new_admitted(
        policy: &IngressOwnershipPolicy,
        sources: ContextSources,
        input: ContextInput<'_>,
    ) -> Result<Self, AdmittedError> {
        if !binding_owned(
            true,
            || sources.backend.belongs_to(policy),
            || {
                sources
                    .access
                    .as_ref()
                    .map(|(source, binding)| (source.belongs_to(policy), binding))
            },
            || {
                sources
                    .provider
                    .as_ref()
                    .map(|(source, binding)| (source.belongs_to(policy), binding))
            },
            |binding| binding.belongs_to(policy),
            |binding| binding.belongs_to(policy),
        ) {
            return Err(invalid().into());
        }
        // Existing domain validation allocates fixed diagnostics on failure.
        // Retain that branch before validation; successful sizing allocates none.
        let validation = policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "context binding validation",
                &[
                    sizing::shared_owner_bytes::<AdapterError>(),
                    "Agent instructions require a retained complete home"
                        .len()
                        .max("runtime status identity is invalid".len())
                        .max("typed ingress layout exceeds supported bounds".len())
                        .max("ingress allocation plan exceeds its supported bounds".len()),
                ],
            )?,
        )?;
        let validated = (|| {
            let path = relative_home(input.home).ok_or_else(|| {
                AdapterError::Unsupported(
                    "Agent instructions require a retained complete home".into(),
                )
            })?;
            input.identity.validate()?;
            let tools = Shape::serialized(&input.tools)?.retained::<Vec<serde_json::Value>>()?;
            Ok::<_, AdapterError>((path, tools))
        })();
        let (path, tools) = match validated {
            Ok(value) => value,
            Err(error) => return Err(validation.initialize(|| error).into()),
        };
        let path_bytes =
            crate::managed_context_relocation_policy::instruction_capacity(
                path.len(),
            )
            .ok_or_else(invalid)?;
        let storage = policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "initial context binding",
                &[
                    sizing::shared_owner_bytes::<Binding>(),
                    input.handle.as_str().len(),
                    input.identity.sandbox_id.len(),
                    input.identity.home_identity.len(),
                    path_bytes,
                    input.cwd.len(),
                    tools,
                ],
            )?,
        )?;
        let binding = storage.initialize(|| {
            let owned_path = instructions_path(path, path_bytes);
            Binding {
                backend: HostedShared::Admitted(sources.backend),
                handle: input.handle.clone(),
                identity: input.identity.clone(),
                path: owned_path,
                cwd: input.cwd.to_owned(),
                tools: input.tools.to_vec(),
                installed_transport: std::sync::RwLock::new(None),
                access: sources.access.map(|(source, binding)| {
                    (HostedShared::Admitted(source), Initial::Admitted(binding))
                }),
                provider: sources.provider.map(|(source, binding)| {
                    (HostedShared::Admitted(source), Initial::Admitted(binding))
                }),
            }
        });
        drop(validation);
        Ok(Self(Shared::Admitted(binding)))
    }

    // formal: blocked — Require the original context and all actual optional source owners. | Counted Arc custody | Observe the original root and sources in checked order; only admitted bindings under the same policy pass. | hosted::live::managed_context::binding_membership_tests::erased_backend_and_binding_keep_exact_attachment_custody
    pub(in crate::hosted::live) fn require_owner(
        &self,
        policy: &IngressOwnershipPolicy,
    ) -> Result<(), AdmissionRefusal> {
        if !binding_owned(
            self.0.belongs_to(policy),
            || self.0.backend.belongs_to(policy),
            || {
                self.0
                    .access
                    .as_ref()
                    .map(|(source, binding)| (source.belongs_to(policy), binding))
            },
            || {
                self.0
                    .provider
                    .as_ref()
                    .map(|(source, binding)| (source.belongs_to(policy), binding))
            },
            |binding| matches!(binding, Initial::Admitted(value) if value.belongs_to(policy)),
            |binding| matches!(binding, Initial::Admitted(value) if value.belongs_to(policy)),
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}
