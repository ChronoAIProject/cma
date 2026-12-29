use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn index_stage_rule(stage: Option<&str>, result: Stage) -> bool {
    let leaf = seq!["IXSCAN"@, "DISTINCT_SCAN"@, "EXPRESS_IXSCAN"@];
    let branch = seq!["LIMIT"@, "SKIP"@, "FETCH"@, "PROJECTION_SIMPLE"@,
        "PROJECTION_DEFAULT"@, "PROJECTION_COVERED"@, "SHARD_MERGE"@, "SINGLE_SHARD"@,
        "SHARDING_FILTER"@, "OR"@, "SORT_MERGE"@, "AND_HASH"@, "AND_SORTED"@];
    match stage {
        None => result == Stage::Children,
        Some(value) => {
            &&& (result == Stage::Index) == leaf.contains(value@)
            &&& (result == Stage::Children) == branch.contains(value@)
        },
    }
}

pub open spec fn index_direction_rule(direction: i64, result: bool) -> bool {
    result == (-1 <= direction <= 1 && direction != 0)
}

pub open spec fn label_byte(value: u8) -> bool {
    65 <= value <= 90 || 48 <= value <= 57 || value == 95
}

pub open spec fn public_label_rule(label: Seq<u8>, result: bool) -> bool {
    result == (label.len() <= 64 && forall |index: int| 0 <= index < label.len() ==> label_byte(#[trigger] label[index]))
}

pub open spec fn label_separator_rule(character: char, result: bool) -> bool {
    result == (65 <= character as int <= 90)
}

}
