use super::*;
use crate::hosted::live::{HostedAccessToolBinding, HostedProviderToolBinding};
#[cfg(test)]
use crate::hosted_managed_context_policy::ContextToolAuthority;

pub(in crate::hosted::live) type ToolTransport =
    crate::managed_context_transport::ToolTransport<
        HostedAccessToolBinding,
        HostedProviderToolBinding,
        crate::ingress_budget::SharedOwned<HostedAccessToolBinding>,
        crate::ingress_budget::SharedOwned<HostedProviderToolBinding>,
    >;

#[cfg(test)]
#[path = "ingress_tests.rs"]
mod ingress_tests;

use crate::managed_context_transport::{select, unique_tool_index, ToolRoute};

fn server(transport: &ToolTransport) -> serde_json::Value {
    match transport.binding() {
        ToolRoute::Access(binding) => binding.acp_server(),
        ToolRoute::Provider(binding) => binding.acp_server(),
    }
}

impl HostedContextRefresh {
    pub(in crate::hosted::live) fn tools_frame(
        &self,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<crate::hosted::live::retained_json::JsonFrame> {
        if policy.is_none() {
            return Ok(crate::hosted::live::retained_json::JsonFrame::legacy(
                serde_json::Value::Array(self.tools()),
            ));
        }
        self.tools_frame_for_transport(None, policy)
    }

    pub(in crate::hosted::live) fn tools_frame_for_transport(
        &self,
        transport: Option<&ToolTransport>,
        policy: Option<&crate::ingress_budget::IngressOwnershipPolicy>,
    ) -> crate::Result<crate::hosted::live::retained_json::JsonFrame> {
        use crate::hosted::live::{acp::ingress::typed::Shape, retained_json::JsonFrame};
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
        let descriptor = match transport.map(ToolTransport::binding) {
            Some(ToolRoute::Access(binding)) => binding.acp_server_plan()?.requested_bytes(),
            Some(ToolRoute::Provider(binding)) => binding.acp_server_plan()?.requested_bytes(),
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
                tools[index] = server(transport);
            }
            serde_json::Value::Array(tools)
        })))
    }

    // formal: blocked — Prepare only the checked original unique tool authority. | RwLock and asynchronous source binding | Forward the checked Access or Provider route to the matching typed source with the original installed binding. | hosted::live::managed_context::transport_admission::tests::admitted_tool_binding_is_shared_through_installation_and_repeated_preparation
    pub(in crate::hosted::live) async fn prepare_transport(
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
            Some(ToolRoute::Access((source, binding))) => source
                .prepare_transport(binding, origin, session, sequence)
                .await
                .map(ToolTransport::Access),
            Some(ToolRoute::Provider((source, binding))) => source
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

    pub(in crate::hosted::live) fn tools_for_transport(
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
            tools[index] = server(transport);
        }
        Ok(tools)
    }

    // formal: blocked — Confirm and install only the checked exact tool authority. | Source confirmation and RwLock | Use the checked Access or Provider route with the original bound source before installing its successful acknowledgement. | hosted::live::managed_context::transport_admission::tests::admitted_tool_failures_keep_categories_and_never_install_unconfirmed_bindings
    pub(in crate::hosted::live) async fn confirm_transport(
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
        match select(
            self.0
                .access
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            self.0
                .provider
                .as_ref()
                .map(|(source, binding)| (source, &**binding)),
            Some(transport),
        ) {
            Some(ToolRoute::Access((source, binding))) => {
                source.confirm_transport(binding, session, sequence).await?;
            }
            Some(ToolRoute::Provider((source, binding))) => {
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
