verus! {

pub open spec fn inventory_limits_admitted_rule(limits: &InventoryLimits, admitted: bool) -> bool {
    admitted <==> 1 <= limits.page_size <= 128 && limits.rows <= 100_000 && limits.pages <= 4_096
        && limits.source_bytes <= 67_108_864 && limits.output_bytes <= 16_777_216
        && limits.timeout_ns <= 60_000_000_000
}

pub open spec fn inventory_destination_argument_rule(arguments: Seq<&str>, path: Option<&str>) -> bool {
    let command = arguments.len() == 2 && arguments[0]@ == "--turn-budget-inventory"@;
    &&& path.is_some() <==> command
    &&& path matches Some(destination) ==> destination@ == arguments[1]@
}

pub open spec fn inventory_reopened_file_rule(
    before: &InventoryPublishedFile, opened: &InventoryFileIdentity, accepted: bool,
) -> bool {
    accepted <==> before.regular && before.mode as int % 512 == 384 && before.links == 1
        && before.identity == *opened
}

pub open spec fn inventory_scope_matches_rule(initial: &str, current: &str, accepted: bool) -> bool {
    accepted <==> initial@ == current@
}

pub open spec fn inventory_unresolved_count_rule(
    selected: usize, settled: usize, count: Option<usize>,
) -> bool {
    match count {
        Some(unresolved) => selected as int == settled as int + unresolved as int,
        None => selected < settled,
    }
}

pub open spec fn inventory_has_command_prefix(bytes: Seq<u8>, flag: Seq<u8>) -> bool {
    bytes.len() >= flag.len() && forall |i: int| 0 <= i < flag.len() ==> #[trigger] bytes[i] == flag[i]
}

pub open spec fn inventory_command_prefix_rule(bytes: Seq<u8>, flag: Seq<u8>, matches_flag: bool) -> bool {
    matches_flag <==> inventory_has_command_prefix(bytes, flag)
}

pub open spec fn inventory_command_selected_rule(arguments: Seq<&[u8]>, flag: Seq<u8>, selected: bool) -> bool {
    selected <==> exists |i: int| 0 <= i < arguments.len() && #[trigger] inventory_has_command_prefix(arguments[i]@, flag)
}

pub open spec fn inventory_destination_plan_rule(
    canonical: bool, absent: Option<bool>, action: InventoryDestination,
) -> bool {
    match action {
        InventoryDestination::Refuse => !canonical || absent == Some(false),
        InventoryDestination::CheckTarget => canonical && absent.is_none(),
        InventoryDestination::Create => canonical && absent == Some(true),
    }
}

}
