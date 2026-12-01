//! Preserve exact directory incarnations through the retained reopen receipt.

use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::{AdapterError, Result};

pub(super) fn bind_tombstones(
    mut requested: Vec<RetainedDirectoryTombstone>,
    runtime: &RuntimeIdentity,
) -> Result<Vec<RetainedDirectoryTombstone>> {
    if requested.iter().any(|entry| {
        entry.home_identity != runtime.home_identity
            || entry.incarnation_id.is_empty()
            || !entry.path.starts_with('/')
    }) {
        return Err(AdapterError::Rejected(
            "retained reopen tombstones have invalid home or directory authority".into(),
        ));
    }
    requested.sort_by(|left, right| {
        (&left.path, &left.incarnation_id).cmp(&(&right.path, &right.incarnation_id))
    });
    requested.dedup();
    Ok(requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_replacements_keep_their_full_incarnation_and_home_authority() {
        let runtime = RuntimeIdentity {
            sandbox_id: "sbx_retained".into(),
            generation: 7,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let original = RetainedDirectoryTombstone {
            home_identity: runtime.home_identity.clone(),
            incarnation_id: "workspace_a".into(),
            path: "/home/test/workspace".into(),
        };
        let replacement = RetainedDirectoryTombstone {
            incarnation_id: "workspace_b".into(),
            ..original.clone()
        };
        assert_eq!(
            bind_tombstones(
                vec![replacement.clone(), original.clone(), original.clone()],
                &runtime,
            )
            .unwrap(),
            [original.clone(), replacement]
        );
        let foreign = RetainedDirectoryTombstone {
            home_identity: "c".repeat(43),
            ..original
        };
        assert!(bind_tombstones(vec![foreign], &runtime).is_err());
    }
}
