//! Compatibility for the helper alias roots named by retained checkpoint requests.

use std::collections::BTreeSet;

use cma_runtime_wire::agent::AgentSlot;

/// The immutable export reads historical homes, so it reconstructs the
/// original archive path vocabulary from that home's enumerated slots.
// formal: blocked — Validate wire AgentSlot spellings with archive_slot and format paths into a BTreeSet. | retained_slots_reconstruct_the_original_paths
pub(crate) fn for_retained_slots(slots: &[AgentSlot]) -> Option<Vec<String>> {
    let mut paths = BTreeSet::from([".codex/tmp/arg0".to_string()]);
    for slot in slots {
        if !cma_runtime::decisions::archive_slot(slot.as_str().as_bytes()) {
            return None;
        }
        paths.insert(format!(".cma/agents/{}/home/tmp/arg0", slot.as_str()));
    }
    Some(paths.into_iter().collect())
}

/// Expand the legacy helper exclusions at archive capture, leaving the wire paths
/// and the original request untouched. Both persisted helper layouts are retained.
// formal: blocked — Format checked helper aliases and deduplicate them with BTreeSet. | retained_helper_contract
pub(crate) fn expand(exclusions: &[String]) -> Vec<String> {
    let mut paths: BTreeSet<String> = exclusions.iter().cloned().collect();
    for path in exclusions {
        if cma_runtime::enforcement::is_retained_helper_root(path.as_bytes()) {
            paths.insert(format!("{path}-linux"));
        }
    }
    paths.into_iter().collect()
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
