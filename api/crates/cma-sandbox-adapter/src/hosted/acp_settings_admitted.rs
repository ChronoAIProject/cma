//! A missing local goal needs a separate native observation only in transport mode.

// formal: blocked — Consult admitted absence once, and only for unknown local state on transport. | Runtime binding Future | Explicit unsafe state is always refused. An absent local goal must have native confirmation. | acp_evidence_tests::goal_query_fails_closed
pub async fn goal_safe<E>(
    observed: Option<bool>,
    transport: bool,
    absent: impl AsyncFnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    match observed {
        Some(safe) => Ok(safe),
        None if transport => absent().await,
        None => Ok(false),
    }
}
