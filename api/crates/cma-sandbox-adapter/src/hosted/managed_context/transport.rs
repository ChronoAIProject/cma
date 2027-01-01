use super::*;
use cma_sandbox_adapter::hosted_managed_context_policy::{context_tool_authority, managed_unique_tool, ContextToolAuthority};
use crate::hosted::{HostedAccessToolBinding, HostedProviderToolBinding};

#[derive(Clone)]
pub(in crate::hosted) enum ToolTransport {
    Access(HostedAccessToolBinding),
    Provider(Box<HostedProviderToolBinding>),
    AdmittedAccess(crate::ingress_budget::SharedOwned<HostedAccessToolBinding>),
    AdmittedProvider(crate::ingress_budget::SharedOwned<HostedProviderToolBinding>),
}

#[cfg(test)]
#[path = "ingress_tests.rs"]
mod ingress_tests;

impl ToolTransport {
    // formal: blocked — Project the original typed binding family. | Layer 3 ToolTransport enum | Map both legacy and admitted Access to Access and both Provider values to Provider before the checked source selection. | hosted::managed_context::transport::ingress_tests::authority_family_matches_all_four_real_transport_variants
    pub(super) fn authority_kind(&self) -> ContextToolAuthority {
        match self {
            Self::Access(_) | Self::AdmittedAccess(_) => ContextToolAuthority::Access,
            Self::Provider(_) | Self::AdmittedProvider(_) => ContextToolAuthority::Provider,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Access(_) | Self::AdmittedAccess(_) => "cma_access",
            Self::Provider(_) | Self::AdmittedProvider(_) => "cmaeg",
        }
    }

    fn server(&self) -> serde_json::Value {
        match self {
            Self::Access(binding) => binding.acp_server(),
            Self::Provider(binding) => binding.acp_server(),
            Self::AdmittedAccess(binding) => binding.acp_server(),
            Self::AdmittedProvider(binding) => binding.acp_server(),
        }
    }
}

// formal: blocked — Observe every actual tool descriptor name for the checked unique selection. | Serde JSON collection and borrowed strings | Use the existing admitted 8,192-node bound for stack projection and preserve the legacy unbounded collection; pass the complete observed roster to the checked decision. | hosted::managed_context::transport::ingress_tests::admitted_tool_replacement_preserves_ambiguity_refusal_without_partial_admission
fn unique_tool_index(tools: &[serde_json::Value], name: &str) -> Option<usize> {
    let mut flags = [false; 8192];
    let matches_name = |tool: &serde_json::Value| {
        tool.get("name").and_then(serde_json::Value::as_str) == Some(name)
    };
    if tools.len() <= flags.len() {
        for (flag, tool) in flags.iter_mut().zip(tools) {
            *flag = matches_name(tool);
        }
        managed_unique_tool(&flags[..tools.len()])
    } else {
        let flags: Vec<_> = tools.iter().map(matches_name).collect();
        managed_unique_tool(&flags)
    }
}

impl HostedContextRefresh {
    pub(in crate::hosted) fn tools_frame(
        &self,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<crate::hosted::retained_json::JsonFrame> {
        if policy.is_none() {
            return Ok(crate::hosted::retained_json::JsonFrame::legacy(
                serde_json::Value::Array(self.tools()),
            ));
        }
        self.tools_frame_for_transport(None, policy)
    }

    pub(in crate::hosted) fn tools_frame_for_transport(
        &self,
        transport: Option<&ToolTransport>,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<crate::hosted::retained_json::JsonFrame> {
        use crate::hosted::{acp::ingress::typed::Shape, retained_json::JsonFrame};
        use crate::ingress_budget::{AllocationPlan, IngressClass};
        let Some(policy) = policy else {
            return Ok(JsonFrame::legacy(serde_json::Value::Array(
                self.tools_for_transport(transport)?,
            )));
        };
        self.require_owner(policy)?;
        // Keep one installed binding snapshot through sizing and construction.
        // Admission is nonwaiting and no async operation runs under this lock.
        let installed = self
            .0
            .installed_transport
            .read()
            .expect("transport state lock");
        let transport = transport.or(installed.as_ref());
        let replacement = if let Some(transport) = transport {
            let index = unique_tool_index(&self.0.tools, transport.name()).ok_or_else(|| {
                AdapterError::Unsupported("managed tool connection is ambiguous".into())
            })?;
            Some((index, transport))
        } else {
            None
        };
        let descriptor = match transport {
            Some(ToolTransport::Access(binding)) => binding.acp_server_plan()?.requested_bytes(),
            Some(ToolTransport::Provider(binding)) => binding.acp_server_plan()?.requested_bytes(),
            Some(ToolTransport::AdmittedAccess(binding)) => {
                binding.acp_server_plan()?.requested_bytes()
            }
            Some(ToolTransport::AdmittedProvider(binding)) => {
                binding.acp_server_plan()?.requested_bytes()
            }
            None => 0,
        };
        let storage = policy.reserve(
            IngressClass::Data,
            AllocationPlan::new(
                "retained conversation tools",
                &[
                    Shape::serialized(&self.0.tools)?.retained::<serde_json::Value>()?,
                    descriptor,
                ],
            )?,
        )?;
        Ok(JsonFrame::admitted(storage.initialize(|| {
            let mut tools = self.0.tools.clone();
            if let Some((index, transport)) = replacement {
                tools[index] = transport.server();
            }
            serde_json::Value::Array(tools)
        })))
    }

    // formal: blocked — Prepare only the checked original unique tool authority. | RwLock and asynchronous source binding | Forward the checked Access or Provider route to the matching typed source with the original installed binding. | hosted::managed_context::transport_admission::tests::admitted_tool_binding_is_shared_through_installation_and_repeated_preparation
    pub(in crate::hosted) async fn prepare_transport(
        &self,
        session: &str,
        sequence: u64,
        origin: Option<&str>,
    ) -> crate::Result<Option<ToolTransport>> {
        let Some(origin) = origin else {
            return Ok(None);
        };
        let installed = self
            .0
            .installed_transport
            .read()
            .expect("transport state lock")
            .clone();
        let route = context_tool_authority(
            self.0.access.is_some(), self.0.provider.is_some(),
            installed.as_ref().map(ToolTransport::authority_kind),
        );
        let result = match (route, &self.0.access, &self.0.provider, installed.as_ref()) {
            (Some(ContextToolAuthority::Access), Some((source, binding)), None, None) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(ToolTransport::Access),
            (Some(ContextToolAuthority::Access), Some((source, _)), None, Some(ToolTransport::Access(binding))) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(ToolTransport::Access),
            (Some(ContextToolAuthority::Access), Some((source, _)), None, Some(ToolTransport::AdmittedAccess(binding))) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(ToolTransport::Access),
            (Some(ContextToolAuthority::Provider), None, Some((source, binding)), None) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(|binding| ToolTransport::Provider(Box::new(binding))),
            (Some(ContextToolAuthority::Provider), None, Some((source, _)), Some(ToolTransport::Provider(binding))) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(|binding| ToolTransport::Provider(Box::new(binding))),
            (Some(ContextToolAuthority::Provider), None, Some((source, _)), Some(ToolTransport::AdmittedProvider(binding))) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(|binding| ToolTransport::Provider(Box::new(binding))),
            _ => Err(AdapterError::Unsupported(
                "conversation has no unique tool transport authority".into(),
            )),
        };
        result.map(Some).map_err(|error| match error {
            AdapterError::Rejected(_) => AdapterError::Unsupported(
                "retained tool transport authority refused maintenance".into(),
            ),
            other => other,
        })
    }

    pub(in crate::hosted) fn tools_for_transport(
        &self,
        transport: Option<&ToolTransport>,
    ) -> crate::Result<Vec<serde_json::Value>> {
        let installed = self
            .0
            .installed_transport
            .read()
            .expect("transport state lock")
            .clone();
        let mut tools = self.0.tools.clone();
        if let Some(transport) = transport.or(installed.as_ref()) {
            let index = unique_tool_index(&tools, transport.name()).ok_or_else(|| {
                AdapterError::Unsupported("managed tool connection is ambiguous".into())
            })?;
            tools[index] = transport.server();
        }
        Ok(tools)
    }

    // formal: blocked — Confirm and install only the checked exact tool authority. | Source confirmation and RwLock | Use the checked Access or Provider route with the original bound source before installing its successful acknowledgement. | hosted::managed_context::transport_admission::tests::admitted_tool_failures_keep_categories_and_never_install_unconfirmed_bindings
    pub(in crate::hosted) async fn confirm_transport(
        &self,
        transport: &ToolTransport,
        session: &str,
        sequence: u64,
    ) -> crate::Result<()> {
        if matches!(&self.0, Shared::Admitted(_)) {
            return Err(AdapterError::Unsupported(
                "admitted context transport requires an ownership policy".into(),
            ));
        }
        let route = context_tool_authority(
            self.0.access.is_some(), self.0.provider.is_some(), Some(transport.authority_kind()),
        );
        match (route, transport, &self.0.access, &self.0.provider) {
            (Some(ContextToolAuthority::Access), ToolTransport::Access(binding), Some((source, _)), None) => {
                source.confirm_transport(binding, session, sequence).await?;
            }
            (Some(ContextToolAuthority::Access), ToolTransport::AdmittedAccess(binding), Some((source, _)), None) => {
                source.confirm_transport(binding, session, sequence).await?;
            }
            (Some(ContextToolAuthority::Provider), ToolTransport::Provider(binding), None, Some((source, _))) => {
                source.confirm_transport(binding, session, sequence).await?;
            }
            (Some(ContextToolAuthority::Provider), ToolTransport::AdmittedProvider(binding), None, Some((source, _))) => {
                source.confirm_transport(binding, session, sequence).await?;
            }
            _ => {
                return Err(AdapterError::Unavailable(
                    "tool confirmation source is unavailable".into(),
                ))
            }
        }
        *self
            .0
            .installed_transport
            .write()
            .expect("transport state lock") = Some(transport.clone());
        Ok(())
    }
}
