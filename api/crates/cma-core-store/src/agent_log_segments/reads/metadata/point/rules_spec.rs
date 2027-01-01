use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn metadata_point_read_rule<Budget, OptionValue>(
    budget: Option<Budget>, projection: Option<OptionValue>, sort: Option<OptionValue>,
    snapshot: bool, result: MetadataPoint<Budget, OptionValue>,
) -> bool {
    match result {
        MetadataPoint::Budgeted { budget: retained, sort: order } => budget == Some(retained) && order == sort,
        MetadataPoint::Standard { snapshot: retained } =>
            budget is None && projection is None && sort is None && retained == snapshot,
        MetadataPoint::WithOptions { projection: fields, sort: order, snapshot: retained } =>
            budget is None && (projection is Some || sort is Some)
            && (fields, order, retained) == (projection, sort, snapshot),
    }
}

pub open spec fn metadata_point_options_rule<OptionValue>(
    projection: Option<OptionValue>, sort: Option<OptionValue>, snapshot: bool,
    options: PointOptions<OptionValue>,
) -> bool {
    &&& (options.projection, options.sort) == (projection, sort)
    &&& match options.concern {
        Some(level) => snapshot && level@ == "snapshot"@,
        None => !snapshot,
    }
}

}
