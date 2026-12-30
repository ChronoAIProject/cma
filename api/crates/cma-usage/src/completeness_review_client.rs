use super::*;
use std::cmp::Ordering;

verus! {

fn row(start: u64, end: u64) -> (out: Contribution)
    ensures out.kind == ContributionKind::Lifecycle,
        out.coverage == Coverage::Missing,
        out.dimension == Dimension::Cpu,
        out.interval.start_ms == Number(start),
        out.interval.end_ms == Number(end),
        out.resource.id@.len() == 0 && out.resource.generation@.len() == 0,
        out.facts@.len() == 0,
{
    Contribution {
        dimension: Dimension::Cpu,
        resource: Resource { id: String::new(), generation: String::new() },
        interval: Interval { start_ms: Number(start), end_ms: Number(end) },
        kind: ContributionKind::Lifecycle,
        binding_revisions: Vec::new(),
        facts: Vec::new(),
        coverage: Coverage::Missing,
    }
}

pub fn check_lifecycle_membership() {
    let contribution = row(0, 20);
    let accepted = validate_contribution_membership(&contribution, Basis::Allocated, true, false);
    assert(accepted == Ok(()));
    let duplicate = validate_contribution_membership(&contribution, Basis::Allocated, true, true);
    assert(duplicate matches Err(reason) && reason@ == "unexpected_or_duplicate_contribution"@); // checks completeness_contract::contribution_membership_rule as contribution_membership with check_lifecycle_membership in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_indexed_fact_membership() {
    proof { reveal_strlit(""); reveal_strlit("x"); }
    let facts = [FactRef {
        stream_id: String::new(),
        fact_id: String::new(),
        event_id: String::new(),
        event_digest: String::new(),
        evidence_revision: Number(1),
    }];
    assert(facts@.len() == 1);
    assert(facts@[0].fact_id@ =~= ""@);
    assert(""@.len() == 0 && "x"@.len() == 1);
    let present = find_fact(&facts, "");
    assert(present);
    let absent = find_fact(&facts, "x");
    assert(!absent); // checks completeness_contract::contains_fact as find_fact with check_indexed_fact_membership in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_missing_fact_link() {
    let empty = validate_fact_links(&[], &[]);
    assert(empty == Ok(()));
    let missing = validate_fact_links(&[String::new()], &[]);
    assert(missing matches Err(reason) && reason@ == "unknown_fact_reference"@); // checks completeness_contract::fact_links_valid as validate_fact_links with check_missing_fact_link in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_revision_order() {
    let increasing = valid_revisions(&[Number(1), Number(2)]);
    assert(increasing);
    let duplicate = valid_revisions(&[Number(2), Number(2)]);
    assert(!duplicate); // checks completeness_contract::revision_prefix as valid_revisions with check_revision_order in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_resource_generation() {
    proof { reveal_strlit("x"); }
    let original = Resource { id: String::new(), generation: String::new() };
    let different_generation = Resource { id: String::new(), generation: "x".to_owned() };
    assert(original.generation@.len() == 0);
    assert(different_generation.generation@ =~= "x"@);
    assert("x"@.len() == 1);
    let same = same_resource(&original, &original);
    assert(same);
    let distinct = same_resource(&original, &different_generation);
    assert(!distinct); // checks completeness_contract::resource_same as same_resource with check_resource_generation in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_half_open_contribution_bounds() {
    let first = row(0, 10);
    let overlapping = row(9, 20);
    let adjacent = row(10, 20);
    assert(first.resource.id@ =~= overlapping.resource.id@);
    assert(first.resource.generation@ =~= overlapping.resource.generation@);
    let collision = overlaps(&first, &overlapping);
    assert(collision);
    let separate = overlaps(&first, &adjacent);
    assert(!separate); // checks completeness_contract::pair_overlaps as overlaps with check_half_open_contribution_bounds in completeness_contract::completeness_measured_residuals_allow_adjacency_and_refuse_overlap
}

pub fn check_dimension_identity() {
    let same = same_dimension(Dimension::Cpu, Dimension::Cpu);
    assert(same);
    let different = same_dimension(Dimension::Cpu, Dimension::Memory);
    assert(!different); // checks completeness_contract::dimension_identity_rule as same_dimension with check_dimension_identity in completeness_contract::completeness_measured_residuals_allow_adjacency_and_refuse_overlap
}

pub fn check_expected_key_interval() {
    let first = row(0, 10);
    let longer = row(0, 20);
    let key = Expected { dimension: Dimension::Cpu, resource: &first.resource, interval: &first.interval };
    let other = Expected { dimension: Dimension::Cpu, resource: &longer.resource, interval: &longer.interval };
    let same = same_expected(&key, &key);
    assert(same);
    let unequal = same_expected(&key, &other);
    assert(!unequal); // checks completeness_contract::expected_match as same_expected with check_expected_key_interval in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_expected_key_membership() {
    let original = row(0, 10);
    let candidate = Expected { dimension: Dimension::Cpu, resource: &original.resource, interval: &original.interval };
    let different = Expected { dimension: Dimension::Disk, resource: &original.resource, interval: &original.interval };
    let rows = [candidate];
    let present = find_expected(&rows, &rows[0]);
    assert(present);
    let absent = find_expected(&rows, &different);
    assert(!absent); // checks completeness_contract::expected_contains as find_expected with check_expected_key_membership in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_lifecycle_key_membership() {
    let first = row(0, 10);
    let requested = row(0, 11);
    let longer = Expected { dimension: Dimension::Cpu, resource: &requested.resource, interval: &requested.interval };
    let rows = [first];
    let key = Expected { dimension: Dimension::Cpu, resource: &rows[0].resource, interval: &rows[0].interval };
    let present = find_lifecycle(&rows, &key);
    assert(present);
    let absent = find_lifecycle(&rows, &longer);
    assert(!absent); // checks completeness_contract::lifecycle_contains as find_lifecycle with check_lifecycle_key_membership in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_prior_overlap() {
    let earlier = [row(0, 10)];
    let adjacent = row(10, 20);
    let overlap = row(9, 20);
    proof {
        assert(earlier@[0].resource.id@ =~= overlap.resource.id@);
        assert(earlier@[0].resource.generation@ =~= overlap.resource.generation@);
        assert(pair_overlaps(&earlier@[0], &overlap));
    }
    let refused = overlaps_earlier(&earlier, &overlap);
    assert(refused);
    let allowed = overlaps_earlier(&earlier, &adjacent);
    assert(!allowed); // checks completeness_contract::overlaps_prior as overlaps_earlier with check_prior_overlap in completeness_contract::completeness_measured_residuals_allow_adjacency_and_refuse_overlap
}

pub fn check_overlap_list() {
    let adjacent = [row(0, 10), row(10, 20)];
    let accepted = validate_overlaps(&adjacent);
    assert(accepted == Ok(()));
    let overlap = [row(0, 10), row(9, 20)];
    proof {
        assert(overlap@[0].resource.id@ =~= overlap@[1].resource.id@);
        assert(overlap@[0].resource.generation@ =~= overlap@[1].resource.generation@);
        assert(pair_overlaps(&overlap@[0], &overlap@[1]));
        assert(overlap@.take(1)[0] == overlap@[0]);
        assert(overlaps_prior(overlap@.take(1), &overlap@[1]));
        assert(!no_overlap_prefix(overlap@, 2));
    }
    let refused = validate_overlaps(&overlap);
    assert(refused matches Err(reason) && reason@ == "overlapping_contributions"@); // checks completeness_contract::overlap_rule as validate_overlaps with check_overlap_list in completeness_contract::completeness_measured_residuals_allow_adjacency_and_refuse_overlap
}

pub fn check_lifecycle_coverage() {
    let contribution = row(0, 10);
    let required = [Expected { dimension: Dimension::Cpu, resource: &contribution.resource, interval: &contribution.interval }];
    let none = validate_lifecycle_coverage(&[], &required);
    assert(none matches Err(reason) && reason@ == "incomplete_contributor_set"@); // checks completeness_contract::lifecycle_coverage_rule as lifecycle_coverage with check_lifecycle_coverage in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
    let empty = validate_lifecycle_coverage(&[], &[]);
    assert(empty == Ok(()));
}

pub fn check_required_condition() {
    let accepted = require(true, "fixture");
    assert(accepted == Ok(()));
    let refused = require(false, "fixture");
    assert(refused matches Err(reason) && reason@ == "fixture"@); // checks completeness_contract::required_condition_rule as statement_require with check_required_condition in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_whitespace_char() {
    let is_space = whitespace('\u{205f}');
    assert(is_space);
    let letter = whitespace('x');
    assert(!letter); // checks completeness_contract::unicode_whitespace as statement_whitespace with check_whitespace_char in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_utf8_sorting() {
    proof { reveal_strlit(""); reveal_strlit("x"); }
    let before = compare_utf8("", "x");
    assert(before == Ordering::Less);
    let after = compare_utf8("x", "");
    assert(after == Ordering::Greater); // checks completeness_contract::utf8_order as compare_utf8 with check_utf8_sorting in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_utf8_strict_order() {
    proof { reveal_strlit(""); reveal_strlit("x"); }
    let before = utf8_before("", "x");
    assert(before);
    let equal = utf8_before("", "");
    assert(!equal); // checks completeness_contract::lex_before as utf8_before with check_utf8_strict_order in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_producer_hold_grammar(underscore: &str, blank: &str)
    requires underscore.spec_bytes() =~= seq![b'_'], blank.spec_bytes() =~= seq![b' '],
{
    let allowed = hold(underscore);
    assert(allowed);
    proof {
        assert(blank.spec_bytes()[0] == b' ');
        assert(!hold_byte(b' '));
    }
    let invalid = hold(blank);
    assert(!invalid); // checks completeness_contract::hold_valid as statement_hold with check_producer_hold_grammar in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_statement_text(letter: &str, padded: &str)
    requires letter@ =~= seq!['x'], letter.spec_bytes() =~= seq![b'x'],
        padded@ =~= seq![' ', 'x'], padded.spec_bytes() =~= seq![b' ', b'x'],
{
    let allowed = text(letter);
    assert(allowed);
    let leading_blank = text(padded);
    assert(!leading_blank); // checks completeness_contract::text_valid as statement_text with check_statement_text in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_resource_fields(resource: Resource)
    requires resource.id@ =~= seq!['x'], encode_utf8(resource.id@) =~= seq![b'x'],
        resource.generation@ =~= seq!['x'], encode_utf8(resource.generation@) =~= seq![b'x'],
{
    let accepted = valid_resource(&resource);
    assert(accepted);
    let invalid = Resource { id: resource.id, generation: String::new() };
    let refused = valid_resource(&invalid);
    assert(!refused); // checks completeness_contract::resource_valid as valid_resource with check_resource_fields in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_contribution_extent(resource: Resource)
    requires resource.id@ =~= seq!['x'], encode_utf8(resource.id@) =~= seq![b'x'],
        resource.generation@ =~= seq!['x'], encode_utf8(resource.generation@) =~= seq![b'x'],
{
    let contribution = Contribution {
        dimension: Dimension::Cpu,
        resource,
        interval: Interval { start_ms: Number(1), end_ms: Number(10) },
        kind: ContributionKind::Lifecycle,
        binding_revisions: Vec::new(),
        facts: Vec::new(),
        coverage: Coverage::Missing,
    };
    let accepted = validate_contribution_shape(&contribution, 1, 10);
    assert(accepted == Ok(()));
    let refused = validate_contribution_shape(&contribution, 1, 9);
    assert(refused matches Err(reason) && reason@ == "invalid_contribution"@); // checks completeness_contract::contribution_shape_rule as contribution_shape with check_contribution_extent in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_header_wire_version(stmt: &Statement)
    requires stmt.schema_version == 2,
{
    let result = stmt.validate_header();
    assert(result matches Err(reason) && reason@ == "invalid_statement_identity"@); // checks completeness_contract::header_rule as validate_header with check_header_wire_version in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_header_without_predecessor(stmt: &Statement)
    requires identity_valid(stmt), stmt.revision.0 == 2, stmt.previous_statement_digest.is_none(),
{
    let result = stmt.validate_header();
    assert(result matches Err(reason) && reason@ == "invalid_statement_predecessor"@);
}

pub fn check_expected_timeline(stmt: &Statement)
    requires stmt.timeline@.len() == 0,
{
    let result = stmt.expected_contributions();
    assert(result matches Err(reason) && reason@ == "invalid_timeline_bound"@); // checks completeness_contract::expected_rule as expected_contributions with check_expected_timeline in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_expected_without_allocations(stmt: &Statement)
    requires
        stmt.timeline@.len() == 1,
        stmt.timeline@[0].interval.start_ms.0 == stmt.scope.start_ms.0,
        stmt.timeline@[0].interval.end_ms.0 == stmt.scope.end_ms.0,
        stmt.scope.start_ms.0 < stmt.scope.end_ms.0,
        0 < stmt.timeline@[0].source_revision.0 <= stmt.capture_revision.0,
        digest_valid(stmt.timeline@[0].source_digest@),
        stmt.timeline@[0].compute.is_none(),
        stmt.timeline@[0].home.is_none(),
{
    let result = stmt.expected_contributions();
    proof {
        assert(slice_valid(&stmt.timeline@[0], stmt.scope.start_ms.0, stmt.scope.end_ms.0, 0,
            stmt.capture_revision.0));
        reveal_with_fuel(expected_sequence, 2);
        assert(expected_sequence(stmt.timeline@).len() == 0);
    }
    assert(result matches Ok(keys) && keys@.len() == 0);
}

pub fn check_fact_stream_bound(stmt: &Statement)
    requires stmt.facts@.len() == 257,
{
    let result = stmt.validated_fact_stream();
    assert(result matches Err(reason) && reason@ == "statement_item_bound"@); // checks completeness_contract::fact_stream_rule as validated_fact_stream with check_fact_stream_bound in completeness_contract::completeness_statement_text_and_collection_refusals
}

pub fn check_empty_fact_stream(stmt: &Statement)
    requires stmt.facts@.len() == 0, stmt.contributions@.len() == 0, stmt.positions@.len() == 1,
{
    let result = stmt.validated_fact_stream();
    assert(result == Ok(()));
}

pub fn check_decoded_shape_priority(stmt: Statement)
    requires stmt.schema_version == 2,
{
    let result = stmt.validate_decoded(false);
    assert(result matches Err(reason) && reason@ == "noncanonical_statement_shape"@); // checks completeness_contract::decoded_rule as statement_from_decoded with check_decoded_shape_priority in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_canonical_decoded_identity(stmt: Statement)
    requires stmt.schema_version == 2,
{
    let result = stmt.validate_decoded(true);
    assert(result matches Err(reason) && reason@ == "invalid_statement_identity"@);
}

pub fn check_canonical_digest(correct: &str, short: &str)
    requires correct.spec_bytes().len() == 64, short.spec_bytes().len() == 63,
        forall |i: int| 0 <= i < 64 ==> correct.spec_bytes()[i] == b'0',
{
    let valid = digest(correct);
    assert(valid); // checks completeness_contract::digest_decision_rule as statement_digest with check_canonical_digest in completeness_contract::completeness_statement_text_and_collection_refusals
    let invalid = digest(short);
    assert(!invalid);
}

pub fn check_statement_uuid(correct: &str, wrong_variant: &str)
    requires
        correct.spec_bytes().len() == 36,
        forall |i: int| 0 <= i < 36 ==> correct.spec_bytes()[i] ==
            if i == 8 || i == 13 || i == 18 || i == 23 { b'-' }
            else if i == 14 { b'4' }
            else if i == 19 { b'8' }
            else { b'0' },
        wrong_variant.spec_bytes().len() == 36,
        wrong_variant.spec_bytes()[19] == b'f',
{
    let accepted = uuid(correct);
    assert(accepted); // checks completeness_contract::uuid_decision_rule as statement_uuid with check_statement_uuid in completeness_validates_the_canonical_uuid_grammar
    let refused = uuid(wrong_variant);
    assert(!refused);
}

pub fn check_position_revision(positive: &Position, zero: &Position)
    requires
        uuid_valid(positive.stream_id@, true), digest_valid(positive.digest@),
        positive.sequence.0 == 1, zero.sequence.0 == 0,
{
    let accepted = valid_position(positive);
    assert(accepted); // checks completeness_contract::position_decision_rule as valid_position with check_position_revision in completeness_contract::completeness_statement_manifest_and_contract
    let refused = valid_position(zero);
    assert(!refused);
}

pub fn check_fact_revision(fact: &FactRef, zero: &FactRef, stream: &String)
    requires
        fact.stream_id@ == stream@, uuid_valid(fact.fact_id@, true),
        uuid_valid(fact.event_id@, true), digest_valid(fact.event_digest@),
        fact.evidence_revision.0 == 1, zero.evidence_revision.0 == 0,
{
    let accepted = valid_fact(fact, stream);
    assert(accepted); // checks completeness_contract::fact_decision_rule as valid_fact with check_fact_revision in completeness_contract::completeness_statement_text_and_collection_refusals
    let refused = valid_fact(zero, stream);
    assert(!refused);
}

pub fn check_lifecycle_slice(slice: &LifecycleSlice)
    requires
        slice.interval.start_ms.0 == 5, slice.interval.end_ms.0 == 10,
        slice.source_revision.0 == 2, digest_valid(slice.source_digest@),
        slice.compute.is_none(), slice.home.is_none(),
{
    let accepted = valid_slice(slice, 5, 10, 1, 2);
    assert(accepted); // checks completeness_contract::slice_decision_rule as valid_slice with check_lifecycle_slice in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
    let repeated = valid_slice(slice, 5, 10, 2, 2);
    assert(!repeated);
}

pub fn check_positions_order(stmt: &Statement, missing: &Statement)
    requires
        stmt.basis == Basis::Allocated, stmt.measured_mapping_revision.is_none(),
        stmt.positions@.len() == 1,
        stmt.positions@[0].basis == Basis::Allocated && stmt.positions@[0].sequence.0 == 1,
        uuid_valid(stmt.positions@[0].stream_id@, true), digest_valid(stmt.positions@[0].digest@),
        missing.positions@.len() == 0,
{
    let accepted = stmt.validate_positions();
    assert(accepted == Ok(())); // checks completeness_contract::positions_rule as validate_positions with check_positions_order in completeness_contract::completeness_statement_manifest_and_contract
    let refused = missing.validate_positions();
    assert(refused matches Err(reason) && reason@ == "invalid_stream_positions"@);
}

pub fn check_prepare_header_order(stmt: &Statement)
    requires stmt.schema_version == 2, stmt.positions@.len() == 0,
{
    let refused = stmt.prepare_validation();
    assert(refused matches Err(reason) && reason@ == "invalid_statement_identity"@); // checks completeness_contract::prepare_rule as prepare_validation with check_prepare_header_order in completeness_contract::completeness_wire_shape_and_refusal_order
}

pub fn check_contribution_row_scope(stmt: &Statement)
    requires
        stmt.contributions@.len() == 1, stmt.facts@.len() == 0,
        stmt.contributions@[0].interval.start_ms.0 == 9,
        stmt.contributions@[0].interval.end_ms.0 == 9,
{
    let refused = stmt.validate_contribution_row(&[], 0);
    assert(refused matches Err(reason) && reason@ == "invalid_contribution"@); // checks completeness_contract::row_decision_rule as validate_row with check_contribution_row_scope in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
}

pub fn check_contribution_rows(stmt: &Statement, malformed: &Statement)
    requires
        stmt.contributions@.len() == 0 && stmt.facts@.len() == 0,
        malformed.contributions@.len() == 1 && malformed.facts@.len() == 0,
        malformed.contributions@[0].interval.start_ms.0 == 9,
        malformed.contributions@[0].interval.end_ms.0 == 9,
{
    let expected: &[Expected<'_>] = &[];
    let accepted = stmt.validate_contribution_rows(expected);
    assert(accepted == Ok(())) by { // checks completeness_contract::rows_rule as validate_rows with check_contribution_rows in completeness_contract::completeness_indexes_keep_row_order_and_interval_boundaries
        reveal(rows_rule);
    }
    let refused = malformed.validate_contribution_rows(expected);
    proof {
        assert(contribution_refusal(malformed, expected@, 0) == Err("invalid_contribution"));
        if let Err(reason) = refused {
            let index = choose |i: int| 0 <= i < malformed.contributions@.len()
                && #[trigger] contribution_refusal(malformed, expected@, i) == Err(reason)
                && rows_prefix(malformed, expected@, i);
            assert(index == 0);
        }
    }
    assert(refused matches Err(reason) && reason@ == "invalid_contribution"@);
}

pub fn check_fact_contribution_bound(stmt: &Statement, empty: &Statement)
    requires
        stmt.facts@.len() == 257,
        empty.facts@.len() == 0 && empty.contributions@.len() == 0 && empty.positions@.len() == 1,
{
    let refused = stmt.validate_facts_and_contributions(&[]);
    assert(refused matches Err(reason) && reason@ == "statement_item_bound"@); // checks completeness_contract::fact_contribution_rule as validate_fact_contribution with check_fact_contribution_bound in completeness_contract::completeness_statement_text_and_collection_refusals
    let accepted = empty.validate_facts_and_contributions(&[]);
    assert(accepted == Ok(()));
}

}
