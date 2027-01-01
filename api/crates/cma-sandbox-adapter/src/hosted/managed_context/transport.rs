//! Select the original unique complete tool descriptor.

use super::super::managed_context_policy::{
    context_tool_authority, managed_unique_tool, ContextToolAuthority,
};

// formal: no decision — Map each tool family to its original protocol name.
pub fn tool_name(kind: ContextToolAuthority) -> &'static str {
    match kind {
        ContextToolAuthority::Access => "cma_access",
        ContextToolAuthority::Provider => "cmaeg",
    }
}

// formal: blocked — Compare the original complete JSON roster with the exact requested family. | Borrowed JSON and stack/heap storage | Keep the original bounded stack projection and the larger legacy roster without collapsing duplicate names. | managed_context_relocation::only_one_matching_tool_descriptor_can_be_replaced
pub fn unique_tool_index(tools: &[serde_json::Value], name: &str) -> Option<usize> {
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

/// Preserve the concrete owner of a prepared or installed tool server.
#[derive(Clone)]
pub enum ToolTransport<A, P, OwnedAccess, OwnedProvider> {
    Access(A),
    Provider(Box<P>),
    AdmittedAccess(OwnedAccess),
    AdmittedProvider(OwnedProvider),
}

/// Use borrowed bindings through the original provider operation.
pub enum ToolRoute<A, P> {
    Access(A),
    Provider(P),
}

impl<A, P, OA: std::ops::Deref<Target = A>, OP: std::ops::Deref<Target = P>>
    ToolTransport<A, P, OA, OP>
{
    // formal: blocked — Resolve both binding storage modes without changing family. | Typed server and shared owner | Observe the actual binding carried by every variant before dispatch. | managed_context_relocation::transport_selection_keeps_original_binding_identity
    pub fn binding(&self) -> ToolRoute<&A, &P> {
        match self {
            Self::Access(value) => ToolRoute::Access(value),
            Self::Provider(value) => ToolRoute::Provider(value),
            Self::AdmittedAccess(value) => ToolRoute::Access(value),
            Self::AdmittedProvider(value) => ToolRoute::Provider(value),
        }
    }

    // formal: no decision — Project the family of the same borrowed binding.
    pub fn authority_kind(&self) -> ContextToolAuthority {
        match self.binding() {
            ToolRoute::Access(_) => ContextToolAuthority::Access,
            ToolRoute::Provider(_) => ContextToolAuthority::Provider,
        }
    }

    // formal: no decision — Project the original protocol label from the typed binding.
    pub fn name(&self) -> &'static str {
        tool_name(self.authority_kind())
    }
}

// formal: blocked — Prepare from the single configured source with precisely the installed binding when present. | Typed references to provider ports of distinct families | context_tool_authority settles ambiguity and foreign transport before any source call. | managed_context_relocation::transport_selection_keeps_original_binding_identity
pub fn select<'a, S, T, A, P, OA, OP>(
    access: Option<(S, &'a A)>,
    provider: Option<(T, &'a P)>,
    installed: Option<&'a ToolTransport<A, P, OA, OP>>,
) -> Option<ToolRoute<(S, &'a A), (T, &'a P)>>
where
    OA: std::ops::Deref<Target = A>,
    OP: std::ops::Deref<Target = P>,
{
    let route = context_tool_authority(
        access.is_some(),
        provider.is_some(),
        installed.map(ToolTransport::authority_kind),
    )?;
    match (route, installed.map(ToolTransport::binding)) {
        (ContextToolAuthority::Access, None) => access.map(ToolRoute::Access),
        (ContextToolAuthority::Provider, None) => provider.map(ToolRoute::Provider),
        (ContextToolAuthority::Access, Some(ToolRoute::Access(binding))) => {
            access.map(|(source, _)| ToolRoute::Access((source, binding)))
        }
        (ContextToolAuthority::Provider, Some(ToolRoute::Provider(binding))) => {
            provider.map(|(source, _)| ToolRoute::Provider((source, binding)))
        }
        _ => None,
    }
}
