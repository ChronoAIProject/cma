verus! {

pub open spec fn contains_span(range: Range, span: Range) -> bool {
    range.from <= span.from && span.to <= range.to
}

pub open spec fn span_covered(ranges: Seq<Range>, span: Range) -> bool {
    exists |index: int| 0 <= index < ranges.len() && contains_span(#[trigger] ranges[index], span)
}

pub open spec fn measured_span_covered_rule(ranges: &[Range], span: Range, covered: bool) -> bool {
    covered <==> span_covered(ranges@, span)
}

pub open spec fn measured_residual_span_rule(physical: &[Range], existing: &[Range], bucket: Range, span: Range, selected: bool) -> bool {
    selected <==> contains_span(bucket, span) && span.from < span.to
        && span_covered(physical@, span) && !span_covered(existing@, span)
}

pub open spec fn measured_residual_extend_rule(previous: Range, next: Range, joined: Option<Range>) -> bool {
    match joined {
        Some(range) => previous.to == next.from && range.from == previous.from && range.to == next.to,
        None => previous.to != next.from,
    }
}

pub open spec fn measured_extent_millis_rule(seconds: u64, result: Option<u64>) -> bool {
    let millis = seconds as int * 1000;
    match result {
        Some(value) => value as int == millis,
        None => millis > u64::MAX,
    }
}

pub open spec fn measured_residual_plan_rule<'a>(
    extent_matches: Option<bool>, residual: &[Range], resource: Option<&'a Resource>,
    result: Result<Option<&'a Resource>, ContributionError>,
) -> bool {
    match result {
        Ok(selected) => extent_matches == Some(true)
            && (selected.is_none() <==> residual@.len() == 0)
            && (selected matches Some(used) ==> resource == Some(used)),
        Err(ContributionError::ExtentOverflow) => extent_matches.is_none(),
        Err(ContributionError::ExtentMismatch) => extent_matches == Some(false),
        Err(ContributionError::MissingResource) =>
            extent_matches == Some(true) && residual@.len() != 0 && resource.is_none(),
        Err(ContributionError::MixedResource) => false,
    }
}

}
