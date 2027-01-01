#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MetadataPoint<Budget, OptionValue> {
    Budgeted {
        budget: Budget,
        sort: Option<OptionValue>,
    },
    Standard {
        snapshot: bool,
    },
    WithOptions {
        projection: Option<OptionValue>,
        sort: Option<OptionValue>,
        snapshot: bool,
    },
}

/// Preserve the budget preference and all options accepted by the selected path.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures metadata_point_read_rule(budget, projection, sort, snapshot, result),
))]
pub fn metadata_point<Budget, OptionValue>(
    budget: Option<Budget>,
    projection: Option<OptionValue>,
    sort: Option<OptionValue>,
    snapshot: bool,
) -> MetadataPoint<Budget, OptionValue> {
    if let Some(budget) = budget {
        MetadataPoint::Budgeted { budget, sort }
    } else if projection.is_none() && sort.is_none() {
        MetadataPoint::Standard { snapshot }
    } else {
        MetadataPoint::WithOptions {
            projection,
            sort,
            snapshot,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PointOptions<OptionValue> {
    pub projection: Option<OptionValue>,
    pub sort: Option<OptionValue>,
    pub concern: Option<&'static str>,
}

/// Keep both supplied options and ask for a snapshot only when the caller has one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures metadata_point_options_rule(projection, sort, snapshot, result),
))]
pub fn point_options<OptionValue>(
    projection: Option<OptionValue>,
    sort: Option<OptionValue>,
    snapshot: bool,
) -> PointOptions<OptionValue> {
    PointOptions {
        projection,
        sort,
        concern: if snapshot { Some("snapshot") } else { None },
    }
}
