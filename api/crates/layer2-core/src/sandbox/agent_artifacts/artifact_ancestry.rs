//! Require all retained Agent artifact ancestry before binding.

pub fn complete_artifact_ancestry<A, W, T>(
    agent: Option<A>,
    workspace: Option<W>,
    worktree: Option<T>,
) -> Option<(A, W, T)> {
    Some((agent?, workspace?, worktree?))
}
