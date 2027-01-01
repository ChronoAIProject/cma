verus! {

pub open spec fn admission_history_policy_rule(
    left: &AdmissionCeilings, right: &AdmissionCeilings, equal: bool,
) -> bool {
    equal <==> *left == *right
}

pub open spec fn admission_history_head_rule(
    revision: u64, cap: usize, length: usize, newest_matches: bool, matches_head: bool,
) -> bool {
    let retained = if (revision as int) < cap as int { revision as int } else { cap as int };
    matches_head <==> newest_matches && length as int == retained
}

pub open spec fn admission_history_link_rule(later: &HistoryLink, earlier: &HistoryLink, linked: bool) -> bool {
    linked <==> later.revision as int == earlier.revision as int + 1 && *later.old == *earlier.new
}

pub open spec fn admission_history_chain_rule(
    revision: u64, cap: usize, newest_matches: bool, links: Seq<HistoryLink>, complete: bool,
) -> bool {
    complete <==> admission_history_head_rule(revision, cap, links.len() as usize, newest_matches, true)
        && (forall |i: int| 1 <= i < links.len()
            ==> #[trigger] admission_history_link_rule(&links[i - 1], &links[i], true))
}

}
