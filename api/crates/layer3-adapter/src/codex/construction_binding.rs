//! Bind the moved source to its original caller types.
cma_sandbox_adapter::codex_hosted_construction!();

impl CodexAdapter {
    /// Build the adapter and retain an inspectable hosted test double.
    // formal: no decision — Forward the original values through Codex in memory.
    #[cfg(any(test, feature = "test-support"))]
    pub fn in_memory(spec: CodexSandboxSpec) -> (Self, InMemoryHostedBackend) {
        let backend = InMemoryHostedBackend::default();
        (Self::with_backend(backend.clone(), spec), backend)
    }
}
