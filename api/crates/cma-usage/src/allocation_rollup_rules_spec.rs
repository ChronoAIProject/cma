use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn allocation_rollup_authority_rule(
    source: &AllocationRollupSource<'_>,
    requested: Range,
    retained: &RetainedAllocationRollup<'_>,
    allowed: bool,
) -> bool {
    let bound = retained.sandbox@ == source.sandbox@ && retained.owner@ == source.owner@;
    let same_window = retained.range == requested
        && retained.day as int == (requested.from as int / 86_400) * 86_400;
    let stopped = source.status@ == "failed"@ || source.status@ == "retired"@;
    let recorded_compute = source.allocation.running
        || source.allocation.cpu_millis != 0 || source.allocation.memory_mib != 0;
    let at_watermark = source.revision == retained.source_watermark
        && (retained.tail_seconds == 0 || !(stopped && recorded_compute));
    let finished_before_later_revisions = source.revision > retained.source_watermark
        && (retained.start_closed || requested.from <= source.created_at)
        && retained.complete && retained.tail_seconds == 0;
    allowed == (retained.version == 3 && retained.has_continuity
        && bound && same_window && (at_watermark || finished_before_later_revisions))
}

pub open spec fn allocation_rollup_raw_source_rule(requested: Seq<&str>, id: &str, selected: bool) -> bool {
    selected == (exists|index: int| 0 <= index < requested.len() && (#[trigger] requested[index])@ == id@)
}

}
