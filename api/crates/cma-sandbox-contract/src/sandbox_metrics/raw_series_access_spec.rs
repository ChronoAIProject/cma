pub use raw_series_label::{exact_label_value, raw_series_label_value};

verus! {
pub closed spec fn raw_series_stored_name(series: &RawPhysicalSeries) -> Seq<char> {
    series.name@
}

pub closed spec fn raw_series_stored_samples(series: &RawPhysicalSeries) -> Seq<RawSample> {
    series.samples@
}

pub open spec fn raw_series_name_matches(stored: Seq<char>, borrowed: Seq<char>) -> bool {
    borrowed == stored
}

pub open spec fn raw_series_samples_match(
    stored: Seq<RawSample>,
    borrowed: Seq<RawSample>,
) -> bool {
    borrowed == stored
}
}
