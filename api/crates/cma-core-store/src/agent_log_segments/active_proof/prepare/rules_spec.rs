use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn active_certificate_prepared_leaves_rule(
    retained: Option<(bool, &[u8])>, scanned: &[u8], action: PreparedActiveProof,
) -> bool {
    &&& (action is Publish) == (retained is None)
    &&& (action is Retain) == (retained matches Some((generic, bytes)) && generic && bytes@ == scanned@)
    &&& (action is Conflict) == (retained matches Some((generic, bytes)) && (!generic || bytes@ != scanned@))
}

pub open spec fn active_certificate_preceding_ordinal_rule(ordinal: i64, result: Option<i64>) -> bool {
    match result {
        None => ordinal <= 0,
        Some(previous) => ordinal > 0 && previous as int + 1 == ordinal as int,
    }
}

pub open spec fn active_certificate_tail_row_rule(
    owner: TailOwner<'_>, expected: i64, row: TailEntry<'_>, result: bool,
) -> bool {
    let addressed = row.agent@ == owner.agent@ && row.sequence as int == expected as int
        && expected <= owner.last;
    let creation_matches = match row.creation {
        None => expected != 1,
        Some((workspace, worktree)) =>
            expected == 1 && workspace@ == owner.workspace@ && worktree@ == owner.worktree@,
    };
    result == (addressed && creation_matches)
}

}
