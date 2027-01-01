//! Budget and family admission for retained report projections.
use crate::sandbox_metrics::MetricsError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_projection_writer_rules_spec.rs");

/// Evaluate the original feature switch and schema inspection count.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionSchemaAction {
    Ready,
    Inspect,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures projection_schema_action_rule(enabled, findings, action)))]
pub fn projection_schema_action(enabled: bool, findings: Option<usize>) -> ProjectionSchemaAction {
    match (enabled, findings) {
        (false, _) | (true, Some(0)) => ProjectionSchemaAction::Ready,
        (true, None) => ProjectionSchemaAction::Inspect,
        (true, Some(_)) => ProjectionSchemaAction::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(budget => ensures projection_writer_budget_rule(configured, reserved, stored, budget)))]
pub fn projection_writer_budget(configured: i64, reserved: i64, stored: i64) -> Option<usize> {
    let ceiling = if configured <= reserved { configured } else { reserved };
    let remaining = ceiling as i128 - stored as i128;
    if remaining < 0 {
        return None;
    }
    let remaining = if remaining > i64::MAX as i128 { i64::MAX as i128 } else { remaining };
    if remaining > usize::MAX as i128 {
        return None;
    }
    Some(if remaining > 33_554_432 { 33_554_432 } else { remaining as usize })
}

#[cfg_attr(verus_keep_ghost, verus_spec(families => ensures projection_optional_omit_order_rule(families@)))]
pub fn projection_optional_omit_order() -> [&'static str; 4] {
    ["chart_explicit_owner", "owner_allocation", "chart_sandbox", "chart_owner"]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OptionalProjectionFamily {
    Ranked,
    AllocatedOwner,
    ExplicitOwnerChart,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OptionalProjectionWork {
    pub family: OptionalProjectionFamily,
    pub label: &'static str,
    pub seconds: u64,
    pub allowed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures projection_optional_work_rule(admin, plan@)))]
pub fn projection_optional_work(admin: bool) -> [OptionalProjectionWork; 3] {
    use OptionalProjectionFamily::*;
    [
        OptionalProjectionWork { family: Ranked, label: "chart_ranked", seconds: 20, allowed: true },
        OptionalProjectionWork { family: AllocatedOwner, label: "owner_allocation", seconds: 2, allowed: admin },
        OptionalProjectionWork { family: ExplicitOwnerChart, label: "chart_explicit_owner", seconds: 10, allowed: admin },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures projection_manifest_size_rule(serialized_size, fits)))]
pub fn projection_manifest_size(serialized_size: usize) -> bool {
    serialized_size <= 15 * 1024 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionReadPath {
    Transaction,
    Majority,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionRetainedMarker {
    pub generation: Option<Option<i64>>,
    pub manifest_equal: Option<Option<bool>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionReadback {
    Confirmed,
    Wait,
    NotPublished,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures
    projection_readback_rule(path, retained, expected, answer)
))]
pub fn projection_readback(
    path: ProjectionReadPath,
    retained: Option<ProjectionRetainedMarker>,
    expected: i64,
) -> ProjectionReadback {
    let Some(retained) = retained else {
        return match path {
            ProjectionReadPath::Transaction => ProjectionReadback::Unavailable,
            ProjectionReadPath::Majority => ProjectionReadback::NotPublished,
        };
    };
    if retained.generation == Some(Some(expected)) && retained.manifest_equal == Some(Some(true)) {
        return ProjectionReadback::Confirmed;
    }
    match path {
        ProjectionReadPath::Transaction if retained.generation.is_some() => {
            ProjectionReadback::Unavailable
        }
        ProjectionReadPath::Majority if retained.generation.is_none() && retained.manifest_equal.is_none() => {
            ProjectionReadback::Wait
        }
        _ => ProjectionReadback::NotPublished,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    projection_source_count_rule(actual, expected, matches)
))]
pub fn projection_source_count(actual: u64, expected: i64) -> bool {
    expected >= 0 && actual == expected as u64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionPublication<'a> {
    pub report_id: &'a str,
    pub generation: i64,
    pub rows: i64,
    pub charts: i64,
    pub charge: i64,
    pub room: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    projection_publication_rule(report_id, generation, rows, charts, charge, configured, &plan)
))]
pub fn projection_publication(
    report_id: &str,
    generation: i64,
    rows: i64,
    charts: i64,
    charge: i64,
    configured: i64,
) -> Option<ProjectionPublication<'_>> {
    let room = configured.checked_sub(charge)?;
    Some(ProjectionPublication {
        report_id,
        generation,
        rows,
        charts,
        charge,
        room,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures projection_page_bytes_rule(sizes@, total)))]
pub fn projection_page_bytes(sizes: &[u64]) -> Option<i64> {
    let mut bytes = 0i64;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= bytes,
        index <= sizes.len(),
        bytes as int == projection_prefix_bytes(sizes@, index as int),
        forall |n: int| 0 <= n <= index ==>
            #[trigger] projection_prefix_bytes(sizes@, n) <= i64::MAX as int,
        decreases sizes.len() - index
    ))]
    while index < sizes.len() {
        let size = sizes[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(projection_prefix_bytes(sizes@, index as int + 1)
                == bytes as int + sizes@[index as int] as int);
        }
        if size > (i64::MAX - bytes) as u64 {
            return None;
        }
        bytes += size as i64;
        index += 1;
    }
    Some(bytes)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionContributor<'a> {
    pub owner: &'a str,
    pub kind: &'static str,
    pub metric: i64,
    pub chunk: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures projection_contributor_rule(owner, &row)))]
pub fn projection_contributor(owner: &str) -> ProjectionContributor<'_> {
    ProjectionContributor {
        owner,
        kind: "contributor",
        metric: 0,
        chunk: 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionCharge {
    Exact(i64),
    InvalidEncoding,
    Busy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures projection_embedded_charge_rule(page, serialized, charge)))]
pub fn projection_embedded_charge(page: i64, serialized: u64) -> ProjectionCharge {
    let Some(elements) = serialized.checked_sub(5) else {
        return ProjectionCharge::InvalidEncoding;
    };
    if elements > i64::MAX as u64 {
        return ProjectionCharge::InvalidEncoding;
    }
    match page.checked_add(elements as i64) {
        Some(charge) => ProjectionCharge::Exact(charge),
        None => ProjectionCharge::Busy,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures projection_charge_fits_rule(charge, budget, fits)))]
pub fn projection_charge_fits(charge: i64, budget: usize) -> bool {
    charge >= 0 && charge as u128 <= budget as u128
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionManifestAction {
    Publish(i64),
    Empty,
    Omit { family: &'static str, next: usize },
    Exhausted,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    projection_manifest_action_rule(charge, budget, documents, omission, &action)
))]
pub fn projection_manifest_action(
    charge: Option<i64>,
    budget: usize,
    documents: usize,
    omission: usize,
) -> ProjectionManifestAction {
    if let Some(charge) = charge {
        if projection_charge_fits(charge, budget) {
            return if documents == 0 {
                ProjectionManifestAction::Empty
            } else {
                ProjectionManifestAction::Publish(charge)
            };
        }
    }
    let families = projection_optional_omit_order();
    if omission >= families.len() {
        return ProjectionManifestAction::Exhausted;
    }
    ProjectionManifestAction::Omit {
        family: families[omission],
        next: omission + 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(keeping => ensures projection_keep_family_rule(kind, omitted, keeping)))]
pub fn projection_keep_family(kind: Option<&str>, omitted: &str) -> bool {
    !matches!(kind, Some(kind) if kind == omitted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionFamilyAction {
    Append,
    Skip,
    Return(MetricsError),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures projection_family_action_rule(observed, &action)))]
pub fn projection_family_action(observed: Result<(), MetricsError>) -> ProjectionFamilyAction {
    match observed {
        Ok(()) => ProjectionFamilyAction::Append,
        Err(MetricsError::Busy) => ProjectionFamilyAction::Skip,
        Err(error) => ProjectionFamilyAction::Return(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(read_back => ensures projection_write_needs_readback_rule(matched, read_back)))]
pub fn projection_write_needs_readback(matched: u64) -> bool {
    matched == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionCountTarget {
    Rows,
    Charts,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionCountCheck {
    pub target: ProjectionCountTarget,
    pub expected: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(checks => ensures projection_source_checks_rule(rows, charts, checks@)))]
pub fn projection_source_checks(rows: i64, charts: i64) -> [ProjectionCountCheck; 2] {
    [
        ProjectionCountCheck { target: ProjectionCountTarget::Rows, expected: rows },
        ProjectionCountCheck { target: ProjectionCountTarget::Charts, expected: charts },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionScope<'a> {
    pub principal: &'a str,
    pub admin: bool,
    pub sandbox: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    projection_scope_allowed_rule(enabled, configured@, actual, allowed)
))]
pub fn projection_scope_allowed(
    enabled: bool,
    configured: &[ProjectionScope<'_>],
    actual: &ProjectionScope<'_>,
) -> bool {
    if !enabled {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= configured.len(),
            enabled,
            forall |i: int| 0 <= i < index ==> !(#[trigger] projection_scope_matches(&configured@[i], actual)),
        decreases configured.len() - index,
    ))]
    while index < configured.len() {
        let scope = &configured[index];
        if scope.principal == actual.principal && scope.admin == actual.admin
            && (scope.sandbox.is_none()
                || matches!((scope.sandbox, actual.sandbox), (Some(id), Some(requested)) if id == requested))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(projection_scope_matches(&configured@[index as int], actual));
                assert(exists |i: int| 0 <= i < configured.len()
                    && #[trigger] projection_scope_matches(&configured@[i], actual));
            }
            return true;
        }
        index += 1;
    }
    false
}
