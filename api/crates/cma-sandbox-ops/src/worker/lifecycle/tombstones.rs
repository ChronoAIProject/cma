//! Preserve exact directory incarnations through the retained reopen receipt.

use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::{AdapterError, Result};

use crate::tombstone_rules::normalize_tombstones;

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: no decision — Project original Home, path and incarnation through exact normalization. | tombstone_rules::normalize_tombstones
pub fn bind_tombstones(
    requested: Vec<RetainedDirectoryTombstone>,
    runtime: &RuntimeIdentity,
) -> Result<Vec<RetainedDirectoryTombstone>> {
    let rows = requested
        .iter()
        .map(|entry| {
            (
                entry.home_identity.as_str(),
                entry.path.as_str(),
                entry.incarnation_id.as_str(),
            )
        })
        .collect();
    let normalized = normalize_tombstones(&runtime.home_identity, rows).ok_or_else(|| {
        AdapterError::Rejected(
            "retained reopen tombstones have invalid home or directory authority".into(),
        )
    })?;
    Ok(normalized
        .into_iter()
        .map(|(home, path, incarnation)| RetainedDirectoryTombstone {
            home_identity: home.to_owned(),
            path: path.to_owned(),
            incarnation_id: incarnation.to_owned(),
        })
        .collect())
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

    #[test]
    fn normalization_preserves_each_incarnation_and_refuses_foreign_authority() {
        let runtime = RuntimeIdentity {
            sandbox_id: "sbx_retained".into(),
            generation: 7,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let row = |path: &str, incarnation: &str| RetainedDirectoryTombstone {
            home_identity: runtime.home_identity.clone(),
            incarnation_id: incarnation.into(),
            path: path.into(),
        };
        let original = row("/home/a", "z");
        let next = row("/home/a", "z1");
        let child = row("/home/a/child", "a");
        assert_eq!(
            bind_tombstones(
                vec![child.clone(), next.clone(), original.clone(), next.clone()],
                &runtime,
            )
            .unwrap(),
            [original.clone(), next, child.clone()]
        );
        assert_eq!(bind_tombstones(Vec::new(), &runtime).unwrap(), []);
        let foreign = RetainedDirectoryTombstone {
            home_identity: "c".repeat(43),
            ..original.clone()
        };
        for bad in [foreign, row("/home/a", ""), row("home/a", "z"), row("", "z")] {
            let failure = bind_tombstones(vec![original.clone(), child.clone(), bad], &runtime)
                .unwrap_err();
            assert!(matches!(failure, AdapterError::Rejected(message)
                if message == "retained reopen tombstones have invalid home or directory authority"));
        }
    }

    #[test]
    fn directory_order_uses_the_full_bytes_and_proper_prefixes() {
        use crate::tombstone_rules::compare_directory_bytes;
        use std::cmp::Ordering;

        assert_eq!(compare_directory_bytes(b"/home", b"/home/a"), Ordering::Less);
        assert_eq!(compare_directory_bytes(b"/home/a", b"/home"), Ordering::Greater);
        assert_eq!(compare_directory_bytes(b"/home/a", b"/home/a"), Ordering::Equal);
        assert_eq!(
            compare_directory_bytes("/home/à".as_bytes(), "/home/é".as_bytes()),
            Ordering::Less
        );
    }

    #[test]
    fn reopen_tombstones_keep_distinct_incarnations_of_one_directory() {
        let entries = [
            ("home", "/", "a"),
            ("home", "/", "a"),
            ("home", "/", "b"),
            ("home", "/new", "b"),
        ];
        let expected = vec![entries[0], entries[2], entries[3]];
        assert_eq!(normalize_tombstones("home", entries.to_vec()), Some(expected));
        assert_eq!(normalize_tombstones("home", Vec::new()), Some(Vec::new()));
        for invalid in [
            ("other", "/", "b"),
            ("home", "/", ""),
            ("home", "a", "a"),
            ("home", "", "a"),
        ] {
            assert_eq!(normalize_tombstones("home", vec![entries[0], invalid]), None);
        }
    }
}
