//! Compatibility for the helper alias roots named by retained checkpoint requests.

use std::collections::BTreeSet;

use cma_runtime_wire::agent::AgentSlot;

use cma_runtime::retained_exclusions::{
    archive_exclusion_sequence, checked_archive_output, retained_expansion_plan,
    retained_slot_plan, ArchiveExclusion,
};

/// Reconstruct the original archive path vocabulary from the retained slots.
// formal: blocked — Project wire slots for retained_slot_plan and realize its checked checked_archive_output with BTreeSet and UTF-8 conversion. | retained_slot_plan_contract
pub(crate) fn for_retained_slots(slots: &[AgentSlot]) -> Option<Vec<String>> {
    let names: Vec<_> = slots.iter().map(|slot| slot.as_str().as_bytes()).collect();
    retained_slot_plan(&names).map(sorted_paths)
}

/// Expand only the legacy helper exclusions at archive capture.
// formal: blocked — Realize retained_expansion_plan with BTreeSet and UTF-8 conversion, checking the sequence with checked_archive_output. | retained_expansion_plan_contract
pub(crate) fn expand(exclusions: &[String]) -> Vec<String> {
    let paths: Vec<_> = exclusions.iter().map(|path| path.as_bytes()).collect();
    sorted_paths(retained_expansion_plan(&paths))
}

// formal: blocked — BTreeSet and native binary search propose a sequence and membership indices for checked_archive_output. String::from_utf8 decodes the checked paths. | archive_output_contract
fn sorted_paths(entries: Vec<ArchiveExclusion<'_>>) -> Vec<String> {
    let input = archive_exclusion_sequence(&entries);
    let output: Vec<_> = input
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let positions: Vec<_> = input
        .iter()
        .map(|path| output.binary_search(path).unwrap_or(output.len()))
        .collect();
    checked_archive_output(&input, output, &positions)
        .expect("exact sorted archive paths")
        .into_iter()
        .map(|path| String::from_utf8(path).expect("UTF-8 archive path"))
        .collect()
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
