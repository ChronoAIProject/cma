//! Pure validation rules used by the reporting query decoders.

use crate::{range::Range, rules::report_window};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryRefusal {
    Range,
    Resolution,
    Step(u64),
    Resource,
    OwnerOrRuntime,
    Search,
    Page,
    Forbidden,
    Series,
    OwnerSearch,
    Options,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FINALIZATION_DELAY_SECONDS: u64 = 120;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finalized_range_rule(from, to, now, result)))]
pub fn finalized_range(from: u64, to: u64, now: u64) -> Range {
    Range {
        from,
        to: to
            .min(now.saturating_sub(FINALIZATION_DELAY_SECONDS))
            .max(from),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requested_range_rule(from, to, now, result)))]
pub fn requested_range(
    from: Option<u64>,
    to: Option<u64>,
    now: u64,
) -> Result<Range, QueryRefusal> {
    let to = match to {
        Some(to) => to,
        None => now / 60 * 60,
    };
    let from = match from {
        Some(from) => from,
        None => to.saturating_sub(86_400),
    };
    if !report_window(from, to, now) {
        return Err(QueryRefusal::Range);
    }
    Ok(Range { from, to })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const STEPS: [u64; 16] = [
    60, 120, 180, 240, 300, 600, 900, 1200, 1800, 3600, 7200, 10800, 14400, 21600, 43200, 86400,
];

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires from < to
    ensures chart_fit_rule(from, to, canonical, step, result)
))]
pub fn fits_chart(from: u64, to: u64, canonical: u64, step: u64) -> bool {
    if canonical == 0 || step < canonical || !step.is_multiple_of(canonical) {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn chart_bucket_arithmetic(from: u64, to: u64, canonical: u64, step: u64)
            requires from < to, 0 < canonical <= step
            ensures from as int / step as int <= (to as int - 1) / step as int,
        {
            vstd::arithmetic::div_mod::lemma_div_is_ordered(from as int, to as int - 1, step as int);
        }

        chart_bucket_arithmetic(from, to, canonical, step);
    }
    (to - 1) / step - from / step < 2016
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires from < to
    ensures minimum_resolution_rule(from, to, canonical, result)
))]
pub fn minimum_resolution(from: u64, to: u64, canonical: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            from < to,
            index <= STEPS.len(),
            STEPS@ == chart_steps(),
            forall |i: int| 0 <= i < index
                ==> !eligible_step(from, to, canonical, #[trigger] chart_steps()[i]),
        decreases STEPS.len() - index
    ))]
    while index < STEPS.len() {
        let step = STEPS[index];
        if fits_chart(from, to, canonical, step) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures allowed_resolution_rule(step, result)))]
pub fn allowed_resolution(step: u64) -> bool {
    matches!(
        step,
        60 | 120
            | 180
            | 240
            | 300
            | 600
            | 900
            | 1200
            | 1800
            | 3600
            | 7200
            | 10800
            | 14400
            | 21600
            | 43200
            | 86400
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires range.from < range.to
    ensures report_resolution_rule(range, requested, result)
))]
pub fn report_resolution(range: Range, requested: Option<u64>) -> Result<u64, QueryRefusal> {
    let canonical = match range.to - range.from {
        0..=86_400 => 60,
        86_401..=604_800 => 300,
        _ => 3600,
    };
    let Some(index) = minimum_resolution(range.from, range.to, canonical) else {
        return Err(QueryRefusal::Resolution);
    };
    let minimum = STEPS[index];
    let step = match requested {
        Some(step) => step,
        None => minimum,
    };
    if step < minimum || !allowed_resolution(step) || !step.is_multiple_of(canonical) {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn resolution_witness(range: Range, canonical: u64, index: usize, step: Option<u64>,
                result: Result<u64, QueryRefusal>)
                requires
                    canonical == nominal_resolution(range),
                    first_step(range.from, range.to, canonical, index as int),
                    result == selected_resolution(step, canonical, index as int),
                ensures report_resolution_rule(range, step, result),
            {
                assert(exists |i: int| #[trigger] first_step(range.from, range.to, canonical, i)
                    && result == selected_resolution(step, canonical, i));
            }

            resolution_witness(range, canonical, index, requested, Err(QueryRefusal::Step(minimum)));
        }
        return Err(QueryRefusal::Step(minimum));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn resolution_success_witness(range: Range, canonical: u64, index: usize, step: Option<u64>,
            result: Result<u64, QueryRefusal>)
            requires
                canonical == nominal_resolution(range),
                first_step(range.from, range.to, canonical, index as int),
                result == selected_resolution(step, canonical, index as int),
            ensures report_resolution_rule(range, step, result),
        {
            assert(exists |i: int| #[trigger] first_step(range.from, range.to, canonical, i)
                && result == selected_resolution(step, canonical, i));
        }

        resolution_success_witness(range, canonical, index, requested, Ok(step));
    }
    Ok(step)
}

/// Return the report window and step, with range errors taking priority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures report_window_and_step_rule(from, to, now, step, result)))]
pub fn report_window_and_step(
    from: Option<u64>,
    to: Option<u64>,
    now: u64,
    step: Option<u64>,
) -> Result<(Range, u64), QueryRefusal> {
    let range = requested_range(from, to, now)?;
    let step = report_resolution(range, step)?;
    Ok((range, step))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures opaque_id_rule(bytes@, prefix@, result)))]
pub fn opaque_id_bytes(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() || bytes.len() - prefix.len() != 32 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= prefix.len(), prefix.len() <= bytes.len(),
            forall |j: int| 0 <= j < i ==> #[trigger] bytes@[j] == prefix@[j],
        decreases prefix.len() - i
    ))]
    while i < prefix.len() {
        if bytes[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prefix.len() <= i <= bytes.len(), bytes.len() - prefix.len() == 32,
            forall |j: int| 0 <= j < prefix.len() ==> #[trigger] prefix@[j] == bytes@[j],
            forall |j: int| prefix.len() <= j < i ==> lower_hex(#[trigger] bytes@[j]),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        if !matches!(bytes[i], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        i += 1;
    }
    true
}

/// UTF-8 encodes Unicode control characters as one ASCII byte or a C2 pair.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_free(bytes@) == result))]
pub fn no_control(bytes: &[u8]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= bytes.len(),
            forall |j: int| 0 <= j < i ==> !control_at(bytes@, j),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if byte <= 0x1f
            || byte == 0x7f
            || (byte == 0xc2 && i + 1 < bytes.len() && matches!(bytes[i + 1], 0x80..=0x9f))
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(control_at(bytes@, i as int)); }
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == literal_text(value, max)))]
pub fn literal_text_bytes(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    !blank_text(value) && bytes.len() <= max && no_control(bytes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_rule(limit, cursor_len, owner_sort, admin, result)))]
pub fn page_limit(
    limit: Option<u16>,
    cursor_len: Option<usize>,
    owner_sort: bool,
    admin: bool,
) -> Result<u16, QueryRefusal> {
    let limit = limit.unwrap_or(50);
    if !(1..=200).contains(&limit) || matches!(cursor_len, Some(len) if len > 4096) {
        return Err(QueryRefusal::Page);
    }
    if owner_sort && !admin {
        return Err(QueryRefusal::Forbidden);
    }
    Ok(limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupBy {
    #[default]
    Total,
    Owner,
    Sandbox,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "GroupBy", rename = "GroupBy", rename_all = "snake_case")]
enum GroupByWire {
    Total,
    Owner,
    Sandbox,
}

impl Serialize for GroupBy {
    // formal: no decision — Encode the selected grouping through the wire definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        GroupByWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for GroupBy {
    // formal: no decision — Decode the grouping through the wire definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        GroupByWire::deserialize(deserializer)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures series_rule(group, top, series_id, admin, result)))]
pub fn series_limit(
    group: GroupBy,
    top: Option<u16>,
    series_id: Option<&str>,
    admin: bool,
) -> Result<usize, QueryRefusal> {
    if matches!(group, GroupBy::Owner) && !admin {
        return Err(QueryRefusal::Forbidden);
    }
    let top = top.unwrap_or(10);
    if !(1..=20).contains(&top) {
        return Err(QueryRefusal::Series);
    }
    if let Some(id) = series_id {
        if !literal_text_bytes(id, 256)
            || matches!(group, GroupBy::Total)
            || (matches!(group, GroupBy::Sandbox)
                && !opaque_id_bytes(id.as_bytes(), &[115, 98, 120, 95]))
        {
            return Err(QueryRefusal::Series);
        }
    }
    Ok(usize::from(top))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_rule(search, limit, cursor_len, result)))]
pub fn owner_limit(
    search: &str,
    limit: Option<u16>,
    cursor_len: Option<usize>,
) -> Result<u16, QueryRefusal> {
    if !search.is_empty() && !literal_text_bytes(search, 128) {
        return Err(QueryRefusal::OwnerSearch);
    }
    page_limit(limit, cursor_len, false, true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures option_rule(sandbox, search@, owner, selected, cursor_len, limit, result)))]
pub fn option_limit(
    sandbox: bool,
    search: &[u8],
    owner: Option<&[u8]>,
    selected: Option<&[u8]>,
    cursor_len: Option<usize>,
    limit: Option<u16>,
) -> Result<u16, QueryRefusal> {
    let limit = limit.unwrap_or(50);
    if !(1..=50).contains(&limit) || search.len() > 128 || !no_control(search) {
        return Err(QueryRefusal::Options);
    }
    if let Some(value) = owner {
        if !sandbox || value.is_empty() || value.len() > 255 || !no_control(value) {
            return Err(QueryRefusal::Options);
        }
    }
    if let Some(value) = selected {
        if cursor_len.is_some()
            || !search.is_empty()
            || value.is_empty()
            || value.len() > 255
            || !no_control(value)
        {
            return Err(QueryRefusal::Options);
        }
    }
    if matches!(cursor_len, Some(len) if len == 0 || len > 4096) {
        return Err(QueryRefusal::Options);
    }
    Ok(limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures filter_identity_rule(sandbox, agent, owner, runtime, result)))]
pub fn filter_identity(
    sandbox: Option<&[u8]>,
    agent: Option<&[u8]>,
    owner: Option<&str>,
    runtime: Option<&str>,
) -> Result<(), QueryRefusal> {
    if matches!(sandbox, Some(id) if !opaque_id_bytes(id, &[115, 98, 120, 95]))
        || matches!(agent, Some(id) if !opaque_id_bytes(id, &[97, 103, 116, 95]))
    {
        return Err(QueryRefusal::Resource);
    }
    if matches!(owner, Some(value) if !literal_text_bytes(value, 256))
        || matches!(runtime, Some(value) if !literal_text_bytes(value, 512))
    {
        return Err(QueryRefusal::OwnerOrRuntime);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures normalized_search_rule(search, result)))]
pub fn normalized_search(search: &str) -> Result<(), QueryRefusal> {
    if !search.is_empty() && !literal_text_bytes(search, 128) {
        return Err(QueryRefusal::Search);
    }
    Ok(())
}

/// Status values are indexed by their established report order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures status_ranks_rule(ranks@, result@)))]
pub fn canonical_status_ranks(ranks: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    let mut rank = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant rank <= 9, status_prefix(ranks@, result@, rank),
            ranks_in_order(result@),
        decreases 9 - rank
    ))]
    while rank < 9 {
        if contains_rank(ranks, rank) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn include_rank(ranks: Seq<u8>, output: Seq<u8>, rank: u8)
                    requires rank < 9, status_prefix(ranks, output, rank), ranks.contains(rank), ranks_in_order(output),
                    ensures status_prefix(ranks, output.push(rank), (rank + 1) as u8), ranks_in_order(output.push(rank)),
                {
                    assert forall |r: u8| (#[trigger] output.push(rank).contains(r)) == (r <= rank && ranks.contains(r)) by {
                        vstd::seq_lib::lemma_seq_contains_after_push(output, rank, r);
                    }
                }

                include_rank(ranks@, result@, rank);
            }
            result.push(rank);
        } else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn skip_rank(ranks: Seq<u8>, output: Seq<u8>, rank: u8)
                    requires rank < 9, status_prefix(ranks, output, rank), !ranks.contains(rank),
                    ensures status_prefix(ranks, output, (rank + 1) as u8),
                {
                }

                skip_rank(ranks@, result@, rank);
            }
        }
        rank += 1;
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rank_membership_rule(ranks@, rank, result)))]
pub fn contains_rank(ranks: &[u8], rank: u8) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= ranks.len(), forall |j: int| 0 <= j < i ==> #[trigger] ranks@[j] != rank,
        decreases ranks.len() - i
    ))]
    while i < ranks.len() {
        if ranks[i] == rank {
            return true;
        }
        i += 1;
    }
    false
}

/// Blank fields contain only characters removed by Unicode trim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == blank_rule(value@)))]
pub fn blank_text(value: &str) -> bool {
    let mut chars = value.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            chars_remaining(&chars).len() <= value@.len(),
            chars_remaining(&chars) == value@.skip(value@.len() - chars_remaining(&chars).len()),
            forall |i: int| 0 <= i < value@.len() - chars_remaining(&chars).len()
                ==> crate::completeness_contract::unicode_whitespace(#[trigger] value@[i]),
            vstd::std_specs::iter::IteratorSpec::decrease(&chars) is Some,
        decreases chars_remaining(&chars).len()
    ))]
    loop {
        match chars.next() {
            None => return true,
            Some(c) if !crate::completeness_contract::whitespace(c) => return false,
            Some(_) => {}
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportIdentity<'a> {
    pub sandbox: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub runtime: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_bytes_rule(text, result)))]
pub fn optional_bytes(text: Option<&str>) -> Option<&[u8]> {
    match text {
        Some(text) => Some(text.as_bytes()),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures report_identity_rule(filters, result)))]
pub fn validate_report_identity(filters: &ReportIdentity<'_>) -> Result<(), QueryRefusal> {
    filter_identity(
        optional_bytes(filters.sandbox),
        optional_bytes(filters.agent),
        filters.owner,
        filters.runtime,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures prepare_report_input_rule(from, to, now, requested_step, filters, result)
))]
pub fn prepare_report_input(
    from: Option<u64>,
    to: Option<u64>,
    now: u64,
    requested_step: Option<u64>,
    filters: &ReportIdentity<'_>,
) -> Result<(Range, u64), QueryRefusal> {
    let window = report_window_and_step(from, to, now, requested_step)?;
    validate_report_identity(filters)?;
    Ok(window)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueryMessage {
    Invalid(&'static str),
    Step(u64),
    Forbidden,
}

impl QueryRefusal {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures query_message_rule(self, result)))]
    pub fn message(self) -> QueryMessage {
        use QueryMessage::Invalid;
        match self {
            Self::Range => Invalid("Use a past half-open UTC range of at most 30 days."),
            Self::Resolution => Invalid("No supported chart resolution."),
            Self::Step(minimum) => QueryMessage::Step(minimum),
            Self::Resource => Invalid("Invalid resource ID."),
            Self::OwnerOrRuntime => Invalid("Invalid owner or runtime version."),
            Self::Search => {
                Invalid("Search must be a literal name or ID prefix of at most 128 characters.")
            }
            Self::Page => Invalid("Use a valid cursor and limit from 1 through 200."),
            Self::Forbidden => QueryMessage::Forbidden,
            Self::Series => Invalid("Invalid series selection; top must be from 1 through 20."),
            Self::OwnerSearch => {
                Invalid("Owner search must be a literal prefix of at most 128 characters.")
            }
            Self::Options => Invalid("Invalid filter option query."),
        }
    }
}
