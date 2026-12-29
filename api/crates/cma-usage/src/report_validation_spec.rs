verus! {

use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn finalized_range_rule(from: u64, to: u64, now: u64, result: Range) -> bool {
    let maximum_end = if now as int - 120 < to { now as int - 120 } else { to as int };
    result.from == from
        && result.to == if maximum_end < from { from as int } else { maximum_end }
}

pub open spec fn requested_range_rule(from: Option<u64>, to: Option<u64>, now: u64,
    result: Result<Range, QueryRefusal>) -> bool {
    let end = to.unwrap_or((now - now % 60) as u64);
    let start = from.unwrap_or((if end > 86_400 { end - 86_400 } else { 0 }) as u64);
    if 0 < end as int - start <= 30 * 86_400 && end <= now {
        result matches Ok(range) && range.from == start && range.to == end
    } else {
        result == Err(QueryRefusal::Range)
    }
}

pub open spec fn chart_steps() -> Seq<u64> {
    seq![60u64, 120, 180, 240, 300, 600, 900, 1200, 1800, 3600, 7200, 10800, 14400,
        21600, 43200, 86400]
}

pub open spec fn eligible_step(from: u64, to: u64, canonical: u64, step: u64) -> bool {
    0 < canonical <= step && step % canonical == 0
        && 1 + ((to as int - 1) / step as int) - (from as int / step as int) <= 2_016
}

pub open spec fn chart_fit_rule(from: u64, to: u64, canonical: u64, step: u64, result: bool) -> bool {
    result <==> eligible_step(from, to, canonical, step)
}

pub open spec fn first_step(from: u64, to: u64, canonical: u64, index: int) -> bool {
    &&& 0 <= index < chart_steps().len()
    &&& eligible_step(from, to, canonical, chart_steps()[index])
    &&& forall |i: int| 0 <= i < index
        ==> !eligible_step(from, to, canonical, #[trigger] chart_steps()[i])
}

pub open spec fn minimum_resolution_rule(from: u64, to: u64, canonical: u64,
    minimum: Option<usize>) -> bool {
    match minimum {
        Some(index) => first_step(from, to, canonical, index as int),
        None => forall |i: int| 0 <= i < chart_steps().len()
            ==> !eligible_step(from, to, canonical, #[trigger] chart_steps()[i]),
    }
}

proof fn chart_bucket_arithmetic(from: u64, to: u64, canonical: u64, step: u64)
    requires from < to, 0 < canonical <= step
    ensures from as int / step as int <= (to as int - 1) / step as int,
{
    vstd::arithmetic::div_mod::lemma_div_is_ordered(from as int, to as int - 1, step as int);
}

pub open spec fn allowed_resolution_rule(step: u64, result: bool) -> bool {
    result == chart_steps().contains(step)
}

pub open spec fn nominal_resolution(range: Range) -> u64 {
    let seconds = range.to as int - range.from;
    if seconds <= 86_400 { 60 } else if seconds <= 604_800 { 300 } else { 3600 }
}

pub open spec fn selected_resolution(step: Option<u64>, canonical: u64, index: int) -> Result<u64, QueryRefusal> {
    let minimum = chart_steps()[index];
    let selected = step.unwrap_or(minimum);
    if selected >= minimum && chart_steps().contains(selected) && selected % canonical == 0 {
        Ok(selected)
    } else {
        Err(QueryRefusal::Step(minimum))
    }
}

pub open spec fn report_resolution_rule(range: Range, step: Option<u64>,
    result: Result<u64, QueryRefusal>) -> bool {
    let canonical = nominal_resolution(range);
    match result {
        Err(QueryRefusal::Resolution) => forall |i: int| 0 <= i < chart_steps().len()
            ==> !eligible_step(range.from, range.to, canonical, #[trigger] chart_steps()[i]),
        _ => exists |i: int| #[trigger] first_step(range.from, range.to, canonical, i)
            && result == selected_resolution(step, canonical, i),
    }
}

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

pub open spec fn report_window_and_step_rule(from: Option<u64>, to: Option<u64>, now: u64,
    step: Option<u64>, result: Result<(Range, u64), QueryRefusal>) -> bool {
    if requested_range_rule(from, to, now, Err(QueryRefusal::Range)) {
        result == Err(QueryRefusal::Range)
    } else {
        exists |range: Range| #[trigger] requested_range_rule(from, to, now, Ok(range))
            && match result {
                Ok((actual, seconds)) => actual == range && report_resolution_rule(range, step, Ok(seconds)),
                Err(reason) => report_resolution_rule(range, step, Err(reason)),
            }
    }
}

pub open spec fn lower_hex(b: u8) -> bool {
    48 <= b <= 57 || 97 <= b <= 102
}

pub open spec fn opaque_id_rule(bytes: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result <==> bytes.len() == prefix.len() + 32
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] prefix[i] == bytes[i])
        && (forall |i: int| prefix.len() <= i < bytes.len() ==> lower_hex(#[trigger] bytes[i]))
}

pub open spec fn control_at(bytes: Seq<u8>, i: int) -> bool {
    let byte = bytes[i];
    byte < 32 || byte == 127 || (byte == 194 && i + 1 < bytes.len() && 128 <= bytes[i + 1] < 160)
}

pub open spec fn control_free(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> !#[trigger] control_at(bytes, i)
}

pub open spec fn literal_text(bytes: Seq<u8>, blank: bool, max: usize) -> bool {
    !blank && bytes.len() <= max && control_free(bytes)
}

pub open spec fn page_rule(limit: Option<u16>, cursor_len: Option<usize>, owner_sort: bool,
    admin: bool, result: Result<u16, QueryRefusal>) -> bool {
    let count = limit.unwrap_or(50);
    let valid = 1 <= count <= 200 && cursor_len.unwrap_or(0) <= 4096;
    result == if !valid { Err(QueryRefusal::Page) }
        else if owner_sort && !admin { Err(QueryRefusal::Forbidden) } else { Ok(count) }
}

pub open spec fn series_rule(group: GroupBy, top: Option<u16>, id: Option<&[u8]>,
    blank: bool, admin: bool, result: Result<usize, QueryRefusal>) -> bool {
    let count = top.unwrap_or(10);
    let valid_id = match id {
        None => true,
        Some(id) => literal_text(id@, blank, 256) && group != GroupBy::Total
            && (group == GroupBy::Sandbox ==> opaque_id_rule(id@, seq![115u8, 98, 120, 95], true)),
    };
    result == if group == GroupBy::Owner && !admin { Err(QueryRefusal::Forbidden) }
        else if 1 <= count <= 20 && valid_id { Ok(count as usize) }
        else { Err(QueryRefusal::Series) }
}

pub open spec fn owner_rule(search: Seq<u8>, blank: bool, limit: Option<u16>,
    cursor_len: Option<usize>, result: Result<u16, QueryRefusal>) -> bool {
    if search.len() == 0 || literal_text(search, blank, 128) {
        page_rule(limit, cursor_len, false, true, result)
    } else {
        result == Err(QueryRefusal::OwnerSearch)
    }
}

pub open spec fn option_text(value: Option<&[u8]>) -> bool {
    value matches None || (value matches Some(text) && 0 < text@.len() <= 255 && control_free(text@))
}

pub open spec fn option_rule(sandbox: bool, search: Seq<u8>, owner: Option<&[u8]>,
    selected: Option<&[u8]>, cursor_len: Option<usize>, limit: Option<u16>,
    result: Result<u16, QueryRefusal>) -> bool {
    let count = limit.unwrap_or(50);
    let valid = 1 <= count <= 50 && search.len() <= 128 && control_free(search)
        && option_text(owner) && option_text(selected)
        && 1 <= cursor_len.unwrap_or(1) <= 4096
        && (owner.is_some() ==> sandbox)
        && (selected.is_some() ==> cursor_len.is_none() && search.len() == 0);
    result == if valid { Ok(count) } else { Err(QueryRefusal::Options) }
}

pub open spec fn optional_id(value: Option<&[u8]>, prefix: Seq<u8>) -> bool {
    value matches None || (value matches Some(id) && opaque_id_rule(id@, prefix, true))
}

pub open spec fn optional_literal(value: Option<&[u8]>, blank: bool, max: usize) -> bool {
    value matches None || (value matches Some(value) && literal_text(value@, blank, max))
}

pub open spec fn filter_identity_rule(sandbox: Option<&[u8]>, agent: Option<&[u8]>,
    owner: Option<&[u8]>, owner_blank: bool, runtime: Option<&[u8]>, runtime_blank: bool,
    result: Result<(), QueryRefusal>) -> bool {
    result == if !optional_id(sandbox, seq![115u8, 98, 120, 95])
            || !optional_id(agent, seq![97u8, 103, 116, 95]) { Err(QueryRefusal::Resource) }
        else if !optional_literal(owner, owner_blank, 256) || !optional_literal(runtime, runtime_blank, 512) {
            Err(QueryRefusal::OwnerOrRuntime)
        } else { Ok(()) }
}

pub open spec fn normalized_search_rule(search: Seq<u8>, blank: bool,
    result: Result<(), QueryRefusal>) -> bool {
    result == if search.len() == 0 || literal_text(search, blank, 128) { Ok(()) }
        else { Err(QueryRefusal::Search) }
}


pub open spec fn status_prefix(ranks: Seq<u8>, output: Seq<u8>, ceiling: u8) -> bool {
    &&& forall |i: int| 0 <= i < output.len() ==> #[trigger] output[i] < ceiling
    &&& forall |rank: u8| (#[trigger] output.contains(rank)) == (rank < ceiling && ranks.contains(rank))
}

pub open spec fn ranks_in_order(ranks: Seq<u8>) -> bool {
    forall |i: int, j: int| 0 <= i < j < ranks.len() ==> #[trigger] ranks[i] < #[trigger] ranks[j]
}

pub open spec fn status_ranks_rule(ranks: Seq<u8>, output: Seq<u8>) -> bool {
    status_prefix(ranks, output, 9) && ranks_in_order(output)
}

pub open spec fn rank_membership_rule(ranks: Seq<u8>, rank: u8, result: bool) -> bool {
    result <==> ranks.contains(rank)
}


proof fn include_rank(ranks: Seq<u8>, output: Seq<u8>, rank: u8)
    requires rank < 9, status_prefix(ranks, output, rank), ranks.contains(rank), ranks_in_order(output),
    ensures status_prefix(ranks, output.push(rank), (rank + 1) as u8), ranks_in_order(output.push(rank)),
{
    assert forall |r: u8| (#[trigger] output.push(rank).contains(r)) == (r <= rank && ranks.contains(r)) by {
        vstd::seq_lib::lemma_seq_contains_after_push(output, rank, r);
    }
}

proof fn skip_rank(ranks: Seq<u8>, output: Seq<u8>, rank: u8)
    requires rank < 9, status_prefix(ranks, output, rank), !ranks.contains(rank),
    ensures status_prefix(ranks, output, (rank + 1) as u8),
{
}


pub open spec fn chars_remaining(chars: &std::str::Chars) -> Seq<char> {
    vstd::std_specs::iter::IteratorSpec::remaining(chars)
}

pub open spec fn blank_rule(text: Seq<char>) -> bool {
    forall |i: int| 0 <= i < text.len()
        ==> crate::completeness_contract::unicode_whitespace(#[trigger] text[i])
}

pub open spec fn optional_blank_rule(value: Option<&str>, result: bool) -> bool {
    result <==> (value matches Some(text) && blank_rule(text@))
}


pub open spec fn optional_bytes_rule(text: Option<&str>, result: Option<&[u8]>) -> bool {
    match text {
        Some(text) => result matches Some(bytes) && bytes@ == text.spec_bytes(),
        None => result is None,
    }
}

pub open spec fn optional_opaque_text(value: Option<&str>, prefix: Seq<u8>) -> bool {
    value matches None || (value matches Some(text) && opaque_id_rule(text.spec_bytes(), prefix, true))
}

pub open spec fn optional_plain_text(value: Option<&str>, limit: usize) -> bool {
    value matches None || (value matches Some(text) && literal_text(text.spec_bytes(), blank_rule(text@), limit))
}

pub open spec fn report_identity_rule(filters: &ReportIdentity<'_>, result: Result<(), QueryRefusal>) -> bool {
    result == if !optional_opaque_text(filters.sandbox, seq![115u8, 98, 120, 95])
            || !optional_opaque_text(filters.agent, seq![97u8, 103, 116, 95]) { Err(QueryRefusal::Resource) }
        else if !optional_plain_text(filters.owner, 256) || !optional_plain_text(filters.runtime, 512) {
            Err(QueryRefusal::OwnerOrRuntime)
        } else { Ok(()) }
}

pub open spec fn prepare_report_input_rule(from: Option<u64>, to: Option<u64>, now: u64, requested_step: Option<u64>,
    filters: &ReportIdentity<'_>, result: Result<(Range, u64), QueryRefusal>) -> bool {
    if requested_range_rule(from, to, now, Err(QueryRefusal::Range)) {
        result == Err(QueryRefusal::Range)
    } else if exists |refusal: QueryRefusal| #[trigger] report_window_and_step_rule(from, to, now, requested_step, Err(refusal)) {
        result matches Err(refusal) && report_window_and_step_rule(from, to, now, requested_step, Err(refusal))
    } else {
        match result {
            Ok(window) => report_window_and_step_rule(from, to, now, requested_step, Ok(window)) && report_identity_rule(filters, Ok(())),
            Err(refusal) => report_identity_rule(filters, Err(refusal)),
        }
    }
}


pub open spec fn query_message_rule(refusal: QueryRefusal, message: QueryMessage) -> bool {
    if refusal is Forbidden {
        message is Forbidden
    } else if let QueryRefusal::Step(minimum) = refusal {
        message matches QueryMessage::Step(actual) && actual == minimum
    } else {
        message matches QueryMessage::Invalid(text)
            && text@ == match refusal {
                QueryRefusal::Range => "Use a past half-open UTC range of at most 30 days."@,
                QueryRefusal::Resolution => "No supported chart resolution."@,
                QueryRefusal::Resource => "Invalid resource ID."@,
                QueryRefusal::OwnerOrRuntime => "Invalid owner or runtime version."@,
                QueryRefusal::Search => "Search must be a literal name or ID prefix of at most 128 characters."@,
                QueryRefusal::Page => "Use a valid cursor and limit from 1 through 200."@,
                QueryRefusal::Series => "Invalid series selection; top must be from 1 through 20."@,
                QueryRefusal::OwnerSearch => "Owner search must be a literal prefix of at most 128 characters."@,
                QueryRefusal::Options => "Invalid filter option query."@,
                _ => Seq::<char>::empty(),
            }
    }
}

}
