verus! {

pub open spec fn live_projection_rule(
    owner_matches: bool, newer: bool, inside_cutoff: bool, use_live: bool,
) -> bool {
    use_live <==> owner_matches && newer && inside_cutoff
}

pub open spec fn fleet_row_count_rule(facts: &FleetRowFacts, count: FleetRowCount) -> bool {
    &&& (count.running == 1 <==> !facts.stopped)
    &&& (count.running == 0 <==> facts.stopped)
    &&& (count.excluded == 1 <==> facts.cpu_incomplete || facts.memory_incomplete || facts.disk_incomplete)
    &&& (count.excluded == 0 <==> !facts.cpu_incomplete && !facts.memory_incomplete && !facts.disk_incomplete)
    &&& count.covered_cpu == facts.cpu
    &&& count.covered_memory == facts.memory
    &&& count.covered_disk == facts.disk
}


pub open spec fn keep_report_bucket_rule(covered_is_zero: bool, expected_is_zero: bool, keep: bool) -> bool {
    !keep <==> covered_is_zero && expected_is_zero
}

}
