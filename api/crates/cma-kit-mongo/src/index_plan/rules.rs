#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Index,
    Children,
    Refuse,
}

// Rule — Distinguish an allowed index leaf, a node to inspect recursively, or a refused stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_stage_rule(stage, result)))]
pub fn index_stage(stage: Option<&str>) -> Stage {
    let Some(stage) = stage else {
        return Stage::Children;
    };
    if stage == "IXSCAN" || stage == "DISTINCT_SCAN" || stage == "EXPRESS_IXSCAN" {
        Stage::Index
    } else if stage == "LIMIT"
        || stage == "SKIP"
        || stage == "FETCH"
        || stage == "PROJECTION_SIMPLE"
        || stage == "PROJECTION_DEFAULT"
        || stage == "PROJECTION_COVERED"
        || stage == "SHARD_MERGE"
        || stage == "SINGLE_SHARD"
        || stage == "SHARDING_FILTER"
        || stage == "OR"
        || stage == "SORT_MERGE"
        || stage == "AND_HASH"
        || stage == "AND_SORTED"
    {
        Stage::Children
    } else {
        Stage::Refuse
    }
}

// Rule — Include an index key direction only for the two supported integer values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_direction_rule(direction, result)))]
pub fn is_index_direction(direction: i64) -> bool {
    direction == 1 || direction == -1
}

// Rule — A public explain label has at most 64 bytes and only uppercase ASCII, digits and underscore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_label_rule(label@, result)))]
pub fn is_public_label(label: &[u8]) -> bool {
    if label.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= label.len() <= 64,
            forall |i: int| 0 <= i < index ==> label_byte(#[trigger] label@[i]),
        decreases label.len() - index,
    ))]
    while index < label.len() {
        let byte = label[index];
        if !(byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Insert an underscore only before uppercase ASCII letters in an explain field name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures label_separator_rule(character, result)))]
pub fn needs_label_separator(character: char) -> bool {
    character.is_ascii_uppercase()
}
