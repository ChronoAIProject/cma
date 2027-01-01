verus! {

pub open spec fn projection_schema_action_rule(
    enabled: bool, findings: Option<usize>, action: ProjectionSchemaAction,
) -> bool {
    &&& ((action is Ready) <==> (!enabled || findings == Some(0)))
    &&& ((action is Inspect) <==> (enabled && findings is None))
    &&& ((action is Unavailable) <==> (enabled && match findings {
        Some(count) => count > 0,
        None => false,
    }))
}

pub open spec fn projection_writer_budget_rule(configured: i64, reserved: i64, stored: i64, budget: Option<usize>) -> bool {
    let ceiling = if configured <= reserved { configured as int } else { reserved as int };
    let raw = ceiling - stored as int;
    let signed = if raw > i64::MAX as int { i64::MAX as int } else { raw };
    &&& budget.is_none() <==> signed < 0 || signed > usize::MAX as int
    &&& budget matches Some(bytes) ==> {
        &&& bytes <= 33_554_432
        &&& bytes as int <= signed
        &&& bytes == 33_554_432 || bytes as int == signed
    }
}

pub open spec fn projection_optional_omit_order_rule(families: Seq<&str>) -> bool {
    &&& families.len() == 4
    &&& families[0]@ == "chart_explicit_owner"@
    &&& families[1]@ == "owner_allocation"@
    &&& families[2]@ == "chart_sandbox"@
    &&& families[3]@ == "chart_owner"@
}

pub open spec fn projection_optional_work_rule(admin: bool, plan: Seq<OptionalProjectionWork>) -> bool {
    &&& plan.len() == 3
    &&& plan[0].family is Ranked && plan[0].label@ == "chart_ranked"@
        && plan[0].seconds == 20 && plan[0].allowed
    &&& plan[1].family is AllocatedOwner && plan[1].label@ == "owner_allocation"@
        && plan[1].seconds == 2 && plan[1].allowed == admin
    &&& plan[2].family is ExplicitOwnerChart && plan[2].label@ == "chart_explicit_owner"@
        && plan[2].seconds == 10 && plan[2].allowed == admin
}

pub open spec fn projection_manifest_size_rule(serialized_size: usize, fits: bool) -> bool {
    fits <==> serialized_size <= 15_728_640
}

pub open spec fn projection_readback_rule(
    path: ProjectionReadPath, retained: Option<ProjectionRetainedMarker>,
    expected: i64, answer: ProjectionReadback,
) -> bool {
    let published = retained matches Some(marker)
        && marker.generation == Some(Some(expected)) && marker.manifest_equal == Some(Some(true));
    let awaiting = path is Majority && (retained matches Some(marker)
        && marker.generation.is_none() && marker.manifest_equal.is_none());
    let unavailable = path is Transaction && (retained.is_none()
        || (retained matches Some(marker) && marker.generation.is_some() && !published));
    &&& (answer is Confirmed) <==> published
    &&& (answer is Wait) <==> awaiting
    &&& (answer is Unavailable) <==> unavailable
    &&& (answer is NotPublished) <==> !published && !awaiting && !unavailable
}

pub open spec fn projection_source_count_rule(actual: u64, expected: i64, matches: bool) -> bool {
    matches <==> actual as int == expected as int
}

pub open spec fn projection_publication_rule(
    report_id: &str, generation: i64, rows: i64, charts: i64,
    charge: i64, configured: i64, plan: &Option<ProjectionPublication<'_>>,
) -> bool {
    let room = configured as int - charge as int;
    &&& plan.is_some() <==> i64::MIN as int <= room <= i64::MAX as int
    &&& *plan matches Some(write) ==> {
        &&& write.report_id@ == report_id@
        &&& write.generation == generation
        &&& write.rows == rows && write.charts == charts
        &&& write.charge == charge
        &&& write.room as int + charge as int == configured as int
    }
}

pub open spec fn projection_prefix_bytes(sizes: Seq<u64>, n: int) -> int
    decreases n,
{
    if 0 < n <= sizes.len() {
        projection_prefix_bytes(sizes, n - 1) + sizes[n - 1] as int
    } else {
        0
    }
}

pub open spec fn projection_page_bytes_rule(sizes: Seq<u64>, total: Option<i64>) -> bool {
    let out_of_range = exists |n: int| 0 < n <= sizes.len()
        && #[trigger] projection_prefix_bytes(sizes, n) > i64::MAX as int;
    &&& total.is_none() <==> out_of_range
    &&& total matches Some(bytes) ==> bytes as int == projection_prefix_bytes(sizes, sizes.len() as int)
}

pub open spec fn projection_contributor_rule(owner: &str, row: &ProjectionContributor<'_>) -> bool {
    &&& row.owner@ == owner@
    &&& row.kind@ == "contributor"@
    &&& row.metric == 0 && row.chunk == 0
}

pub open spec fn projection_embedded_charge_rule(page: i64, serialized: u64, charge: ProjectionCharge) -> bool {
    let elements = serialized as int - 5;
    let total = page as int + elements;
    let valid = 0 <= elements <= i64::MAX as int;
    let fits = i64::MIN as int <= total <= i64::MAX as int;
    &&& (charge is InvalidEncoding) <==> !valid
    &&& (charge is Busy) <==> valid && !fits
    &&& charge matches ProjectionCharge::Exact(bytes) ==> valid && bytes as int == total
}

pub open spec fn projection_charge_fits_rule(charge: i64, budget: usize, fits: bool) -> bool {
    fits <==> 0 <= charge as int <= budget as int
}

pub open spec fn projection_manifest_action_rule(
    charge: Option<i64>, budget: usize, documents: usize, omission: usize,
    action: &ProjectionManifestAction,
) -> bool {
    let admissible = charge matches Some(bytes) && projection_charge_fits_rule(bytes, budget, true);
    let omissions = seq!["chart_explicit_owner", "owner_allocation", "chart_sandbox", "chart_owner"];
    &&& (*action is Empty) <==> admissible && documents == 0
    &&& (*action is Publish) <==> admissible && documents > 0
    &&& *action matches ProjectionManifestAction::Publish(bytes) ==> charge == Some(bytes)
    &&& (*action is Exhausted) <==> !admissible && omission >= omissions.len()
    &&& *action matches ProjectionManifestAction::Omit { family, next } ==> {
        &&& !admissible && omission < omissions.len()
        &&& family@ == omissions[omission as int]@
        &&& next as int == omission + 1
    }
}

pub open spec fn projection_keep_family_rule(kind: Option<&str>, omitted: &str, keeping: bool) -> bool {
    !keeping <==> (kind matches Some(original) && original@ == omitted@)
}

pub open spec fn projection_family_action_rule(observed: Result<(), MetricsError>, action: &ProjectionFamilyAction) -> bool {
    &&& (*action is Append) <==> observed is Ok
    &&& (*action is Skip) <==> (observed matches Err(MetricsError::Busy))
    &&& *action matches ProjectionFamilyAction::Return(error) ==> observed == Err(error)
}

pub open spec fn projection_write_needs_readback_rule(matched: u64, read_back: bool) -> bool {
    read_back <==> matched == 0
}

pub open spec fn projection_source_checks_rule(rows: i64, charts: i64, checks: Seq<ProjectionCountCheck>) -> bool {
    &&& checks.len() == 2
    &&& checks[0].target is Rows && checks[0].expected == rows
    &&& checks[1].target is Charts && checks[1].expected == charts
}

pub open spec fn projection_scope_matches(configured: &ProjectionScope<'_>, actual: &ProjectionScope<'_>) -> bool {
    &&& configured.principal@ == actual.principal@
    &&& configured.admin == actual.admin
    &&& configured.sandbox matches Some(id) ==> (actual.sandbox matches Some(requested) && requested@ == id@)
}

pub open spec fn projection_scope_allowed_rule(
    enabled: bool, configured: Seq<ProjectionScope<'_>>, actual: &ProjectionScope<'_>, allowed: bool,
) -> bool {
    allowed <==> (enabled && exists |i: int| 0 <= i < configured.len()
        && #[trigger] projection_scope_matches(&configured[i], actual))
}

}
