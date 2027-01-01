//! Account for the original owned transport binding before retaining it.

// formal: no decision — Project the binding value, two shared pointers and its alignment.
pub fn retained_layout<T>() -> [usize; 3] {
    [size_of::<T>(), 2 * size_of::<usize>(), align_of::<T>()]
}

use super::transport::ToolTransport;

/// Borrowing a shared binding may extend its lifetime only under its original
/// admission. Legacy bindings must first acquire their own reservation.
impl<A, P, OA: Clone, OP: Clone> ToolTransport<A, P, OA, OP> {
    // formal: blocked — Convert uncharged values once and check the exact shared owner on every subsequent retain. | Typed admission and clone callbacks | Never invoke the copy port for an existing owned value or attach a foreign one. | managed_context_relocation::admitted_snapshots_never_share_foreign_storage
    pub fn attach<E>(
        &self,
        access: impl FnOnce(&A) -> Result<OA, E>,
        provider: impl FnOnce(&P) -> Result<OP, E>,
        access_owned: impl FnOnce(&OA) -> bool,
        provider_owned: impl FnOnce(&OP) -> bool,
        foreign: impl FnOnce() -> E,
    ) -> Result<Self, E> {
        match self {
            Self::Access(value) => access(value).map(Self::AdmittedAccess),
            Self::Provider(value) => provider(value).map(Self::AdmittedProvider),
            Self::AdmittedAccess(value) if access_owned(value) => {
                Ok(Self::AdmittedAccess(value.clone()))
            }
            Self::AdmittedProvider(value) if provider_owned(value) => {
                Ok(Self::AdmittedProvider(value.clone()))
            }
            _ => Err(foreign()),
        }
    }
}

// formal: blocked — Pin the original asynchronous port before polling and preserve its actual returned owner. | Opaque future and ingress attachment observation | Refuse a foreign producer before poll and a foreign result before installation. | managed_context_relocation::owned_operation_never_polls_a_foreign_provider
pub async fn complete_owned<F, T, E>(
    operation: Result<F, E>,
    owns_source: impl FnOnce(&F) -> bool,
    owns_result: impl FnOnce(&T) -> bool,
    foreign_source: impl FnOnce() -> E,
    foreign_result: impl FnOnce() -> E,
) -> Result<T, E>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    let operation = operation?;
    if !owns_source(&operation) {
        return Err(foreign_source());
    }
    let result = operation.await?;
    if !owns_result(&result) {
        return Err(foreign_result());
    }
    Ok(result)
}
