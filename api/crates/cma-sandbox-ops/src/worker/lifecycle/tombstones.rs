//! Preserve exact directory incarnations through the retained reopen receipt.

use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::{AdapterError, Result};

use crate::rules::tombstone_valid;

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: core — Legacy tombstone values, sort and dedup; exact home, incarnation and absolute directory guard is proved | rules::tombstone_valid
pub fn bind_tombstones(
    mut requested: Vec<RetainedDirectoryTombstone>,
    runtime: &RuntimeIdentity,
) -> Result<Vec<RetainedDirectoryTombstone>> {
    for entry in &requested {
        if !tombstone_valid(
            &entry.home_identity,
            &runtime.home_identity,
            &entry.incarnation_id,
            entry.path.as_bytes(),
        ) {
            return Err(AdapterError::Rejected(
                "retained reopen tombstones have invalid home or directory authority".into(),
            ));
        }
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
