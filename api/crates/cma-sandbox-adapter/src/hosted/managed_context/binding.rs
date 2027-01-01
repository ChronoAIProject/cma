//! Bind a retained context only through its original attachment and sources.

use super::super::managed_context_policy::{
    context_binding_owned, context_source_owned, ContextSourceOwner,
};
use cma_runtime_wire::{agent_filesystem::valid_path, runtime_status::RuntimeStatusRequest};

pub enum Initial<T, Owned> {
    Legacy(T),
    Admitted(Owned),
}

impl<T, Owned: std::ops::Deref<Target = T>> std::ops::Deref for Initial<T, Owned> {
    type Target = T;
    // formal: no decision — Borrow the value from its existing owner in both storage modes.
    fn deref(&self) -> &T {
        match self {
            Self::Legacy(value) => value,
            Self::Admitted(value) => value,
        }
    }
}

pub struct ContextInput<'a, Handle> {
    pub handle: &'a Handle,
    pub identity: &'a RuntimeStatusRequest,
    pub home: &'a str,
    pub cwd: &'a str,
    pub tools: &'a [serde_json::Value],
}

// formal: blocked — Observe root, backend, access, and provider ownership in that order. | Borrowed attachment checks | Do not consult subsequent owners after an earlier refusal. | managed_context_relocation::binding_ownership_stops_at_the_first_foreign_source
pub fn binding_owned<A, P>(
    root: bool,
    backend: impl FnOnce() -> bool,
    access: impl FnOnce() -> Option<(bool, A)>,
    provider: impl FnOnce() -> Option<(bool, P)>,
    access_owned: impl FnOnce(A) -> bool,
    provider_owned: impl FnOnce(P) -> bool,
) -> bool {
    let backend = root.then(backend);
    let access = if backend == Some(true) {
        access().map(|(source, binding)| ContextSourceOwner {
            source,
            binding: source.then(|| access_owned(binding)),
        })
    } else {
        None
    };
    let provider = if backend == Some(true) && context_source_owned(access) {
        provider().map(|(source, binding)| ContextSourceOwner {
            source,
            binding: source.then(|| provider_owned(binding)),
        })
    } else {
        None
    };
    context_binding_owned(root, backend, access, provider)
}

// formal: blocked — Resolve only a relative Agent path in the original retained Home. | Wire filesystem path validator | Check the exact suffix after the absolute Home prefix before building the instructions path. | managed_context_relocation::relative_home_uses_the_wire_path_rule
pub fn relative_home(home: &str) -> Option<&str> {
    home.strip_prefix("/home/").filter(|path| valid_path(path))
}

// formal: no decision — Append the fixed instruction filename with the already admitted capacity.
pub fn instructions_path(path: &str, capacity: usize) -> String {
    let mut result = String::with_capacity(capacity);
    result.push_str(path);
    result.push_str("/AGENTS.md");
    result
}
