//! Compatibility for the helper alias roots named by retained checkpoint requests.

use std::collections::BTreeSet;

use cma_runtime_wire::agent::AgentSlot;

/// The immutable export reads historical homes, so it reconstructs the
/// original archive path vocabulary from that home's enumerated slots.
// formal: blocked — Validate the retained slot names and construct their sorted archive exclusions. | retained_slots_reconstruct_the_original_paths
pub(crate) fn for_retained_slots(slots: &[AgentSlot]) -> Option<Vec<String>> {
    let mut paths = BTreeSet::from([".codex/tmp/arg0".to_string()]);
    for slot in slots {
        if !legacy_slot(slot.as_str()) {
            return None;
        }
        paths.insert(format!(".cma/agents/{}/home/tmp/arg0", slot.as_str()));
    }
    Some(paths.into_iter().collect())
}

/// Expand the legacy helper exclusions at archive capture, leaving the wire paths
/// and the original request untouched. Both persisted helper layouts are retained.
// formal: blocked — Match retained relative paths and sort the expanded archive exclusions. | checkpoint_archive_adds_only_the_new_generated_alias_siblings
pub(crate) fn expand(exclusions: &[String]) -> Vec<String> {
    let mut paths: BTreeSet<String> = exclusions.iter().cloned().collect();
    for path in exclusions {
        let agent_root = path
            .strip_prefix(".cma/agents/")
            .and_then(|path| path.strip_suffix("/home/tmp/arg0"))
            .is_some_and(legacy_slot);
        if path == ".codex/tmp/arg0" || agent_root {
            paths.insert(format!("{path}-linux"));
        }
    }
    paths.into_iter().collect()
}

// formal: blocked — Read the UTF-8 bytes of the retained archive slot. | archive_slot_contract
fn legacy_slot(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn retained_slots_reconstruct_the_original_paths() {
        use cma_runtime_wire::agent::AgentSlot;

        assert_eq!(super::for_retained_slots(&[]).unwrap(), [".codex/tmp/arg0"],);
        assert_eq!(
            super::for_retained_slots(&[
                AgentSlot::new("agent-z"),
                AgentSlot::new("agent-a"),
                AgentSlot::new("agent-z"),
            ])
            .unwrap(),
            [
                ".cma/agents/agent-a/home/tmp/arg0",
                ".cma/agents/agent-z/home/tmp/arg0",
                ".codex/tmp/arg0",
            ],
        );
        for forbidden in [
            "",
            ".",
            "..",
            "agent.with.dot",
            "agent/home",
            "agent\\home",
            "agent*",
        ] {
            assert!(super::for_retained_slots(&[AgentSlot::new(forbidden)]).is_none());
        }
    }

    #[test]
    fn checkpoint_archive_adds_only_the_new_generated_alias_siblings() {
        let old = vec![
            ".cma/agents/agent-a/home/tmp/arg0".into(),
            ".codex/tmp/arg0".into(),
        ];
        let mut requested = old.clone();
        requested.push("project/tmp/arg0".into());
        requested.push(".cma/agents/agent-z/home/tmp/arg0-sibling".into());
        assert_eq!(
            super::expand(&requested),
            [
                ".cma/agents/agent-a/home/tmp/arg0",
                ".cma/agents/agent-a/home/tmp/arg0-linux",
                ".cma/agents/agent-z/home/tmp/arg0-sibling",
                ".codex/tmp/arg0",
                ".codex/tmp/arg0-linux",
                "project/tmp/arg0",
            ]
        );
        assert_eq!(
            old,
            [".cma/agents/agent-a/home/tmp/arg0", ".codex/tmp/arg0"]
        );
    }
}
