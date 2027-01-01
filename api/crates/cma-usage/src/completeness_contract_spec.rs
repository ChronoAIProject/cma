verus! {

use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

pub open spec fn remaining(iter: &std::str::Chars) -> Seq<char> {
    IteratorSpec::remaining(iter)
}

pub open spec fn uuid_valid(value: Seq<char>, result: bool) -> bool {
    crate::completeness_uuid::canonical_v4_uuid_rule(encode_utf8(value), result)
}

pub open spec fn lower_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn digest_valid(value: Seq<char>) -> bool {
    encode_utf8(value).len() == 64
        && forall |i: int| 0 <= i < 64 ==> lower_hex(#[trigger] encode_utf8(value)[i])
}

pub open spec fn unicode_whitespace(c: char) -> bool {
    let scalar = c as u32;
    9 <= scalar <= 13 || 0x2000 <= scalar <= 0x200a
        || scalar == 0x20 || scalar == 0x85 || scalar == 0xa0 || scalar == 0x1680
        || scalar == 0x2028 || scalar == 0x2029 || scalar == 0x202f || scalar == 0x205f
        || scalar == 0x3000
}

pub open spec fn text_valid(value: Seq<char>) -> bool {
    &&& 0 < encode_utf8(value).len() <= 256
    &&& value.len() > 0
    &&& !unicode_whitespace(value.first())
    &&& !unicode_whitespace(value.last())
    &&& crate::report_validation::control_free(encode_utf8(value))
}

pub open spec fn resource_valid(resource: &Resource) -> bool {
    text_valid(resource.id@) && text_valid(resource.generation@)
}

pub open spec fn hold_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 122 || byte == 95
}

pub open spec fn hold_valid(value: Seq<char>) -> bool {
    let bytes = encode_utf8(value);
    1 <= bytes.len() <= 128 && forall |i: int| 0 <= i < bytes.len() ==> hold_byte(#[trigger] bytes[i])
}

pub open spec fn identity_valid(s: &Statement) -> bool {
    &&& s.schema_version == 1
    &&& s.revision.0 > 0
    &&& uuid_valid(s.statement_id@, true)
    &&& uuid_valid(s.source_epoch@, true)
    &&& text_valid(s.producer_namespace@)
    &&& text_valid(s.sandbox_id@)
    &&& text_valid(s.owner.issuer@)
    &&& text_valid(s.owner.subject@)
    &&& text_valid(s.owner.kind@)
}

pub open spec fn predecessor_valid(s: &Statement) -> bool {
    match s.previous_statement_digest {
        None => s.revision.0 == 1,
        Some(digest) => s.revision.0 != 1 && digest_valid(digest@),
    }
}

pub open spec fn boundary_valid(s: &Statement) -> bool {
    &&& ((s.start_boundary == Boundary::Minute && s.scope.start_ms == s.minute_start_ms)
           || s.start_boundary == Boundary::Birth || s.start_boundary == Boundary::EpochStart)
    &&& ((s.end_boundary == Boundary::Minute && s.scope.end_ms.0 == s.minute_start_ms.0 as int + 60_000)
           || s.end_boundary == Boundary::Retirement || s.end_boundary == Boundary::EpochEnd)
}

pub open spec fn capture_valid(s: &Statement) -> bool {
    s.capture_revision.0 > 0 && s.projected_revision == s.capture_revision
        && s.capture_through_ms.0 >= s.scope.end_ms.0
}

pub open spec fn header_rule(s: &Statement, result: Result<(), &'static str>) -> bool {
    let end = s.minute_start_ms.0 as int + 60_000;
    result == if !identity_valid(s) { Err("invalid_statement_identity") }
        else if !predecessor_valid(s) { Err("invalid_statement_predecessor") }
        else if end > u64::MAX { Err("invalid_minute") }
        else if end > 9_223_372_036_854_775_807 || s.minute_start_ms.0 % 60_000 != 0
            || !(s.minute_start_ms.0 <= s.scope.start_ms.0 < s.scope.end_ms.0 <= end)
        { Err("invalid_minute_scope") }
        else if !boundary_valid(s) { Err("invalid_scope_boundary") }
        else if !capture_valid(s) { Err("incomplete_capture_projection") }
        else if s.producer_hold matches Some(reason) && !hold_valid(reason@) { Err("invalid_producer_hold") }
        else { Ok(()) }
}

pub open spec fn position_valid(p: &Position) -> bool {
    uuid_valid(p.stream_id@, true) && p.sequence.0 > 0 && digest_valid(p.digest@)
}

pub open spec fn positions_valid(s: &Statement) -> bool {
    let positions = s.positions@;
    let measured = s.basis == Basis::Measured;
    &&& measured == s.measured_mapping_revision.is_some()
    &&& positions.len() == if measured { 2int } else { 1int }
    &&& positions[0].basis == Basis::Allocated
    &&& position_valid(&positions[0])
    &&& (measured ==> positions[1].basis == Basis::Measured && position_valid(&positions[1])
        && positions[0].stream_id@ != positions[1].stream_id@)
}

pub open spec fn positions_rule(s: &Statement, result: Result<(), &'static str>) -> bool {
    result == if positions_valid(s) { Ok(()) } else { Err("invalid_stream_positions") }
}


pub open spec fn optional_resource(resource: Option<Resource>) -> bool {
    resource matches None || (resource matches Some(r) && resource_valid(&r))
}

pub open spec fn slice_valid(slice: &LifecycleSlice, cursor: u64, end: u64, previous: u64,
    capture: u64) -> bool {
    &&& slice.interval.start_ms.0 == cursor
    &&& cursor < slice.interval.end_ms.0 <= end
    &&& previous < slice.source_revision.0 <= capture
    &&& digest_valid(slice.source_digest@)
    &&& optional_resource(slice.compute)
    &&& optional_resource(slice.home)
}

pub open spec fn predecessor_end(s: &Statement, i: int) -> u64 {
    if i == 0 { s.scope.start_ms.0 } else { s.timeline@[i - 1].interval.end_ms.0 }
}

pub open spec fn predecessor_revision(s: &Statement, i: int) -> u64 {
    if i == 0 { 0 } else { s.timeline@[i - 1].source_revision.0 }
}

pub open spec fn timeline_prefix(s: &Statement, count: int, cursor: u64, previous: u64) -> bool {
    &&& (cursor == predecessor_end(s, count))
    &&& (previous == predecessor_revision(s, count))
    // The trigger is the whole row. A trigger on the slice alone would lead from each slice to the one before it, without end.
    &&& forall |i: int| 0 <= i < count ==> #[trigger] slice_valid(
        &s.timeline@[i], predecessor_end(s, i), s.scope.end_ms.0,
        predecessor_revision(s, i), s.capture_revision.0,
    )
}

pub open spec fn slice_keys(slice: LifecycleSlice) -> Seq<(Dimension, Resource, Interval)> {
    // This sequence is defined by the three billable dimensions. References are
    // observed only through their field values.
    let compute = match slice.compute {
        Some(resource) => seq![(Dimension::Cpu, resource, slice.interval),
                               (Dimension::Memory, resource, slice.interval)],
        None => seq![],
    };
    let home = match slice.home {
        Some(resource) => seq![(Dimension::Disk, resource, slice.interval)],
        None => seq![],
    };
    compute + home
}

pub open spec fn expected_sequence(slices: Seq<LifecycleSlice>) -> Seq<(Dimension, Resource, Interval)>
    decreases slices.len()
{
    if slices.len() == 0 { seq![] }
    else { expected_sequence(slices.drop_last()) + slice_keys(slices.last()) }
}

pub open spec fn expected_keys(slices: Seq<LifecycleSlice>, keys: Seq<Expected<'_>>) -> bool {
    keys.map_values(|k: Expected<'_>| (k.dimension, *k.resource, *k.interval)) =~= expected_sequence(slices)
}

pub open spec fn expected_rule(s: &Statement, result: Result<Vec<Expected<'_>>, &'static str>) -> bool {
    let len = s.timeline@.len();
    let end = predecessor_end(s, len as int);
    if !(1 <= len <= 256) {
        result == Err("invalid_timeline_bound")
    } else if !timeline_prefix(s, len as int, end, predecessor_revision(s, len as int)) {
        result == Err("invalid_lifecycle_timeline")
    } else if end != s.scope.end_ms.0 {
        result == Err("lifecycle_gap")
    } else {
        result matches Ok(keys) && expected_keys(s.timeline@, keys@)
    }
}

proof fn extend_timeline(s: &Statement, i: usize, cursor: u64, previous: u64)
    requires
        i < s.timeline@.len(),
        timeline_prefix(s, i as int, cursor, previous),
        slice_valid(&s.timeline@[i as int], cursor, s.scope.end_ms.0, previous, s.capture_revision.0),
    ensures timeline_prefix(s, i as int + 1, s.timeline@[i as int].interval.end_ms.0,
        s.timeline@[i as int].source_revision.0),
{
    // Only the position of each slice matters here, not what makes a slice valid.
    hide(slice_valid);
    assert(predecessor_end(s, i as int + 1) == s.timeline@[i as int].interval.end_ms.0);
    assert(predecessor_revision(s, i as int + 1) == s.timeline@[i as int].source_revision.0);
    assert forall |j: int| 0 <= j < i as int + 1 implies #[trigger] slice_valid(
        &s.timeline@[j], predecessor_end(s, j), s.scope.end_ms.0,
        predecessor_revision(s, j), s.capture_revision.0,
    ) by {
        if j == i as int {
            assert(cursor == predecessor_end(s, j));
            assert(previous == predecessor_revision(s, j));
        }
    }
}

proof fn extend_expected(slices: Seq<LifecycleSlice>, i: usize, keys: Seq<Expected<'_>>, before: usize)
    requires
        i < slices.len(),
        expected_keys(slices.take(i as int), keys.take(before as int)),
        keys.skip(before as int).map_values(|k: Expected<'_>| (k.dimension, *k.resource, *k.interval)) =~= slice_keys(slices[i as int]),
        before <= keys.len(),
    ensures expected_keys(slices.take(i as int + 1), keys),
{
    let prefix = slices.take(i as int + 1);
    assert(prefix.drop_last() =~= slices.take(i as int));
    assert(prefix.last() == slices[i as int]);
    assert(keys.take(before as int) + keys.skip(before as int) =~= keys);
    reveal_with_fuel(expected_sequence, 2);
}

}

verus! {

pub open spec fn prepare_rule(s: &Statement, result: Result<Vec<Expected<'_>>, &'static str>) -> bool {
    if !header_rule(s, Ok(())) {
        result matches Err(reason) && header_rule(s, Err(reason))
    } else if !positions_valid(s) {
        result == Err("invalid_stream_positions")
    } else {
        expected_rule(s, result)
    }
}

pub open spec fn shared_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
}

pub open spec fn lex_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    ||| left.len() < right.len() && shared_prefix(left, right, left.len() as int)
    ||| exists |i: int| 0 <= i < left.len() && i < right.len() && #[trigger] left[i] < right[i]
        && shared_prefix(left, right, i)
}

proof fn lex_witness(left: Seq<u8>, right: Seq<u8>, i: int)
    requires 0 <= i < left.len(), i < right.len(), left[i] != right[i], shared_prefix(left, right, i),
    ensures lex_before(left, right) == (left[i] < right[i]),
{
    if left[i] < right[i] {
        assert(exists |j: int| 0 <= j < left.len() && j < right.len() && #[trigger] left[j] < right[j]
            && shared_prefix(left, right, j));
    } else {
        assert forall |j: int| 0 <= j < left.len() && j < right.len() && #[trigger] left[j] < right[j]
        implies !shared_prefix(left, right, j) by {
            if j < i {
                assert(left[j] == right[j]);
            } else if i < j {
                assert(!shared_prefix(left, right, j));
            }
        }
    }
}

pub open spec fn fact_valid(f: &FactRef, target: Seq<char>) -> bool {
    &&& f.stream_id@ == target
    &&& uuid_valid(f.fact_id@, true)
    &&& uuid_valid(f.event_id@, true)
    &&& digest_valid(f.event_digest@)
    &&& f.evidence_revision.0 > 0
}

pub open spec fn canonical_fact_prefix(facts: Seq<FactRef>, count: int) -> bool {
    forall |i: int| 1 <= i < count ==> lex_before(
        encode_utf8(facts[i - 1].fact_id@), encode_utf8((#[trigger] facts[i]).fact_id@),
    )
}

pub open spec fn fact_stream_rule(s: &Statement, result: Result<(), &'static str>) -> bool {
    let facts = s.facts@;
    result == if facts.len() > 256 || s.contributions@.len() > 768 { Err("statement_item_bound") }
        else if !canonical_fact_prefix(facts, facts.len() as int) { Err("noncanonical_fact_set") }
        else if s.positions@.len() == 0 { Err("invalid_stream_positions") }
        else if exists |i: int| 0 <= i < facts.len() && !fact_valid(&#[trigger] facts[i], s.positions@.last().stream_id@) {
            Err("invalid_fact_reference")
        } else { Ok(()) }
}

pub open spec fn contribution_interval_valid(c: &Contribution, start: u64, end: u64) -> bool {
    resource_valid(&c.resource) && start <= c.interval.start_ms.0 < c.interval.end_ms.0 <= end
}

pub open spec fn contribution_fact_prefix(facts: Seq<String>, count: int) -> bool {
    forall |i: int| 1 <= i < count ==> lex_before(encode_utf8(facts[i - 1]@), encode_utf8((#[trigger] facts[i])@))
}

proof fn contribution_fact_step(facts: Seq<String>, index: int)
    requires 1 <= index < facts.len(), contribution_fact_prefix(facts, index),
    ensures
        lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@))
            ==> contribution_fact_prefix(facts, index + 1),
        contribution_fact_prefix(facts, facts.len() as int)
            ==> lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@)),
{
    let adjacent = lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@));
    if adjacent {
        assert forall |j: int| 1 <= j < index + 1 implies lex_before(
            encode_utf8(facts[j - 1]@), encode_utf8((#[trigger] facts[j])@),
        ) by {
            if j < index {
                assert(lex_before(encode_utf8(facts[j - 1]@), encode_utf8(facts[j]@)));
            } else {
                assert(j == index);
            }
        };
        assert(contribution_fact_prefix(facts, index + 1));
    }
    if contribution_fact_prefix(facts, facts.len() as int) {
        assert(adjacent);
    }
}

pub open spec fn revision_prefix(revisions: Seq<Number>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> {
        let value = (#[trigger] revisions[i]).0;
        value > 0 && (i > 0 ==> revisions[i - 1].0 < value)
    }
}

pub open spec fn contribution_shape_rule(c: &Contribution, start: u64, end: u64,
    result: Result<(), &'static str>) -> bool {
    let valid = contribution_interval_valid(c, start, end)
        && contribution_fact_prefix(c.facts@, c.facts@.len() as int)
        && revision_prefix(c.binding_revisions@, c.binding_revisions@.len() as int);
    result == if valid { Ok(()) } else { Err("invalid_contribution") }
}

pub open spec fn contribution_membership_refusal(c: &Contribution, basis: Basis, expected: bool, used: bool) -> Result<(), &'static str> {
    if c.kind == ContributionKind::Lifecycle && (!expected || used) {
        Err("unexpected_or_duplicate_contribution")
    } else if c.kind == ContributionKind::Residual
        && (basis != Basis::Measured || expected || c.facts@.len() == 0) {
        Err("invalid_residual_contribution")
    } else if c.coverage != Coverage::Missing && c.coverage != Coverage::Unresolved && c.facts@.len() == 0 {
        Err("coverage_without_fact")
    } else {
        Ok(())
    }
}

pub open spec fn contribution_membership_rule(c: &Contribution, basis: Basis, expected: bool, used: bool,
    result: Result<(), &'static str>) -> bool {
    result == contribution_membership_refusal(c, basis, expected, used)
}

pub open spec fn nonoverlap_prefix(intervals: Seq<&Interval>, count: int) -> bool {
    forall |i: int| 1 <= i < count ==> intervals[i - 1].end_ms.0 <= (#[trigger] intervals[i]).start_ms.0
}

pub open spec fn interval_order_rule(intervals: Seq<&Interval>, result: Result<(), &'static str>) -> bool {
    result == if nonoverlap_prefix(intervals, intervals.len() as int) { Ok(()) }
        else { Err("overlapping_contributions") }
}

}

verus! {

pub open spec fn utf8_order(left: Seq<u8>, right: Seq<u8>, result: std::cmp::Ordering) -> bool {
    &&& ((result is Less) <==> lex_before(left, right))
    &&& ((result is Greater) <==> lex_before(right, left))
    &&& ((result is Equal) <==> left == right)
}

proof fn utf8_common_prefix(left: Seq<u8>, right: Seq<u8>, common: int)
    requires 0 <= common <= left.len(), common <= right.len(),
        common == left.len() || common == right.len(), shared_prefix(left, right, common),
    ensures lex_before(left, right) == (left.len() < right.len()),
        lex_before(right, left) == (right.len() < left.len()),
        (left == right) == (left.len() == right.len()),
{
    if left.len() == right.len() {
        assert(left =~= right);
    }
}

proof fn utf8_equal(a: Seq<char>, b: Seq<char>)
    requires encode_utf8(a) == encode_utf8(b),
    ensures a == b,
{
    vstd::utf8::encode_utf8_decode_utf8(a);
    vstd::utf8::encode_utf8_decode_utf8(b);
}

proof fn lex_transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    requires lex_before(a, b), lex_before(b, c)
    ensures lex_before(a, c)
{
    let i = if a.len() < b.len() && shared_prefix(a, b, a.len() as int) {
        a.len() as int
    } else {
        choose |i: int| 0 <= i < a.len() && i < b.len() && #[trigger] a[i] < b[i] && shared_prefix(a, b, i)
    };
    let j = if b.len() < c.len() && shared_prefix(b, c, b.len() as int) {
        b.len() as int
    } else {
        choose |j: int| 0 <= j < b.len() && j < c.len() && #[trigger] b[j] < c[j] && shared_prefix(b, c, j)
    };
    let first = if i < j { i } else { j };
    assert(shared_prefix(a, c, first)) by {
        assert forall |k: int| 0 <= k < first implies #[trigger] a[k] == c[k] by {
            assert(a[k] == b[k] && b[k] == c[k]);
        }
    }
    if first < a.len() {
        assert(0 <= first < a.len() && first < c.len() && a[first] < c[first]) by {
            if i < j {
                assert(a[i] < b[i] && b[i] == c[i]);
            } else if j < i {
                assert(a[j] == b[j] && b[j] < c[j]);
            } else {
                assert(a[i] < b[i] && b[i] < c[i]);
            }
        }
        assert(exists |i: int| 0 <= i < a.len() && i < c.len() && #[trigger] a[i] < c[i]
            && shared_prefix(a, c, i));
    }
}

proof fn fact_precedes(facts: Seq<FactRef>, low: int, high: int)
    requires 0 <= low < high < facts.len(), canonical_fact_prefix(facts, facts.len() as int)
    ensures lex_before(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high].fact_id@))
    decreases high - low
{
    assert(lex_before(encode_utf8(facts[high - 1].fact_id@), encode_utf8(facts[high].fact_id@)));
    if low < high - 1 {
        fact_precedes(facts, low, high - 1);
        lex_transitive(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high - 1].fact_id@),
            encode_utf8(facts[high].fact_id@));
    }
}

proof fn exclude_lower(facts: Seq<FactRef>, id: Seq<char>, mid: usize)
    requires mid < facts.len(), canonical_fact_prefix(facts, facts.len() as int),
        lex_before(encode_utf8(facts[mid as int].fact_id@), encode_utf8(id)),
    ensures forall |i: int| 0 <= i <= mid ==> (#[trigger] facts[i]).fact_id@ != id,
{
    assert forall |i: int| 0 <= i <= mid implies (#[trigger] facts[i]).fact_id@ != id by {
        if i < mid {
            fact_precedes(facts, i, mid as int);
            lex_transitive(encode_utf8(facts[i].fact_id@), encode_utf8(facts[mid as int].fact_id@),
                encode_utf8(id));
        }
    }
}

proof fn exclude_upper(facts: Seq<FactRef>, id: Seq<char>, mid: usize)
    requires mid < facts.len(), canonical_fact_prefix(facts, facts.len() as int),
        lex_before(encode_utf8(id), encode_utf8(facts[mid as int].fact_id@)),
    ensures forall |i: int| mid <= i < facts.len() ==> (#[trigger] facts[i]).fact_id@ != id,
{
    assert forall |i: int| mid <= i < facts.len() implies (#[trigger] facts[i]).fact_id@ != id by {
        if mid < i {
            fact_precedes(facts, mid as int, i);
            lex_transitive(encode_utf8(id), encode_utf8(facts[mid as int].fact_id@),
                encode_utf8(facts[i].fact_id@));
        }
    }
}

pub open spec fn contains_fact(facts: Seq<FactRef>, id: Seq<char>) -> bool {
    exists |i: int| 0 <= i < facts.len() && (#[trigger] facts[i]).fact_id@ == id
}

pub open spec fn fact_links_valid(ids: Seq<String>, facts: Seq<FactRef>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> contains_fact(facts, (#[trigger] ids[i])@)
}

pub open spec fn resource_same(left: &Resource, right: &Resource) -> bool {
    left.id@ == right.id@ && left.generation@ == right.generation@
}

pub open spec fn dimension_identity_rule(left: Dimension, right: Dimension, result: bool) -> bool {
    result <==> left == right
}

pub open spec fn required_condition_rule(condition: bool, reason: &'static str, result: Result<(), &'static str>) -> bool {
    result == if condition { Ok(()) } else { Err(reason) }
}

pub open spec fn expected_match(left: &Expected<'_>, right: &Expected<'_>) -> bool {
    left.dimension == right.dimension && left.interval == right.interval && resource_same(left.resource, right.resource)
}

pub open spec fn expected_contains(expected: Seq<Expected<'_>>, key: &Expected<'_>) -> bool {
    exists |i: int| 0 <= i < expected.len() && expected_match(&#[trigger] expected[i], key)
}

pub open spec fn lifecycle_match(row: &Contribution, key: &Expected<'_>) -> bool {
    row.kind == ContributionKind::Lifecycle && row.dimension == key.dimension
        && row.interval == *key.interval && resource_same(&row.resource, key.resource)
}

pub open spec fn lifecycle_contains(rows: Seq<Contribution>, key: &Expected<'_>) -> bool {
    exists |i: int| 0 <= i < rows.len() && lifecycle_match(&#[trigger] rows[i], key)
}

pub open spec fn contribution_refusal(s: &Statement, expected: Seq<Expected<'_>>, i: int) -> Result<(), &'static str> {
    let row = s.contributions@[i];
    let key = Expected { dimension: row.dimension, resource: &row.resource, interval: &row.interval };
    if !contribution_shape_rule(&row, s.scope.start_ms.0, s.scope.end_ms.0, Ok(())) {
        Err("invalid_contribution")
    } else if let Err(reason) = contribution_membership_refusal(
        &row, s.basis, expected_contains(expected, &key), lifecycle_contains(s.contributions@.take(i), &key),
    ) {
        Err(reason)
    } else if !fact_links_valid(row.facts@, s.facts@, row.facts@.len() as int) {
        Err("unknown_fact_reference")
    } else {
        Ok(())
    }
}

proof fn row_refused(s: &Statement, expected: Seq<Expected<'_>>, i: int, reason: &'static str)
    requires 0 <= i < s.contributions@.len(), rows_prefix(s, expected, i),
        contribution_refusal(s, expected, i) == Err(reason),
    ensures rows_rule(s, expected, Err(reason)),
{
    assert(exists |j: int| 0 <= j < s.contributions@.len()
        && #[trigger] contribution_refusal(s, expected, j) == Err(reason) && rows_prefix(s, expected, j));
}

pub open spec fn rows_prefix(s: &Statement, expected: Seq<Expected<'_>>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> #[trigger] contribution_refusal(s, expected, i) == Ok(())
}

pub open spec fn rows_rule(s: &Statement, expected: Seq<Expected<'_>>, result: Result<(), &'static str>) -> bool {
    if s.contributions@.len() == 0 {
        result == Ok(())
    } else {
        match result {
            Ok(()) => rows_prefix(s, expected, s.contributions@.len() as int),
            Err(reason) => exists |i: int| 0 <= i < s.contributions@.len()
                && #[trigger] contribution_refusal(s, expected, i) == Err(reason)
                && rows_prefix(s, expected, i),
        }
    }
}

pub open spec fn pair_overlaps(left: &Contribution, right: &Contribution) -> bool {
    left.dimension == right.dimension && resource_same(&left.resource, &right.resource)
        && left.interval.start_ms.0 < right.interval.end_ms.0
        && right.interval.start_ms.0 < left.interval.end_ms.0
}

pub open spec fn overlaps_prior(rows: Seq<Contribution>, row: &Contribution) -> bool {
    exists |i: int| 0 <= i < rows.len() && pair_overlaps(&#[trigger] rows[i], row)
}

pub open spec fn no_overlap_prefix(rows: Seq<Contribution>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> !overlaps_prior(rows.take(i), &#[trigger] rows[i])
}

pub open spec fn overlap_rule(rows: Seq<Contribution>, result: Result<(), &'static str>) -> bool {
    result == if no_overlap_prefix(rows, rows.len() as int) { Ok(()) }
        else { Err("overlapping_contributions") }
}

pub open spec fn lifecycle_coverage(rows: Seq<Contribution>, expected: Seq<Expected<'_>>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> lifecycle_contains(rows, &#[trigger] expected[i])
}

pub open spec fn lifecycle_coverage_rule(rows: Seq<Contribution>, expected: Seq<Expected<'_>>, result: Result<(), &'static str>) -> bool {
    result == if lifecycle_coverage(rows, expected, expected.len() as int) { Ok(()) }
        else { Err("incomplete_contributor_set") }
}

pub open spec fn fact_contribution_rule(s: &Statement, expected: Seq<Expected<'_>>, result: Result<(), &'static str>) -> bool {
    if !fact_stream_rule(s, Ok(())) {
        fact_stream_rule(s, result)
    } else if !rows_prefix(s, expected, s.contributions@.len() as int) {
        rows_rule(s, expected, result)
    } else if !no_overlap_prefix(s.contributions@, s.contributions@.len() as int) {
        result == Err("overlapping_contributions")
    } else {
        lifecycle_coverage_rule(s.contributions@, expected, result)
    }
}

pub open spec fn statement_rule(s: &Statement, result: Result<(), &'static str>) -> bool {
    if !header_rule(s, Ok(())) {
        header_rule(s, result)
    } else if !positions_valid(s) {
        result == Err("invalid_stream_positions")
    } else if exists |reason: &'static str| #[trigger] expected_rule(s, Err(reason)) {
        result matches Err(reason) && expected_rule(s, Err(reason))
    } else {
        exists |expected: Seq<Expected<'_>>| #[trigger] expected_keys(s.timeline@, expected)
            && fact_contribution_rule(s, expected, result)
    }
}

pub open spec fn decoded_rule(s: &Statement, canonical: bool, result: &Result<Statement, &'static str>) -> bool {
    if !canonical { *result == Err("noncanonical_statement_shape") }
    else {
        match result {
            Ok(statement) => *statement == *s && statement_rule(s, Ok(())),
            Err(reason) => statement_rule(s, Err(*reason)),
        }
    }
}

pub open spec fn digest_decision_rule(value: Seq<char>, result: bool) -> bool {
    result <==> digest_valid(value)
}

pub open spec fn uuid_decision_rule(value: Seq<char>, result: bool) -> bool {
    uuid_valid(value, result)
}

pub open spec fn position_decision_rule(position: &Position, result: bool) -> bool {
    result <==> position_valid(position)
}

pub open spec fn slice_decision_rule(
    slice: &LifecycleSlice, cursor: u64, end: u64, previous: u64, capture: u64, result: bool,
) -> bool {
    result <==> slice_valid(slice, cursor, end, previous, capture)
}

pub open spec fn fact_decision_rule(fact: &FactRef, target: Seq<char>, result: bool) -> bool {
    result <==> fact_valid(fact, target)
}

pub open spec fn row_decision_rule(
    statement: &Statement, expected: Seq<Expected<'_>>, index: int, result: Result<(), &'static str>,
) -> bool {
    result == contribution_refusal(statement, expected, index)
}

}

#[path = "completeness_review_client.rs"]
mod completeness_review_client;
