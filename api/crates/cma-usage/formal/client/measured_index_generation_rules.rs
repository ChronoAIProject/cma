use cma_usage::completeness_contract::digest_valid;
use cma_usage::measured_index_generation_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_generation(digest: &str)
    requires digest_valid(digest@),
{
    let initial = measured_index_generation(IndexedGenerationEvidence {
        generation: 1, revision: 4, writer_floor: digest, predecessor: None,
        cursor: None, backfilled: 0, ready: false, certification: None,
    });
    let missing_cursor = measured_index_generation(IndexedGenerationEvidence {
        generation: 2, revision: 4, writer_floor: digest, predecessor: Some(digest),
        cursor: None, backfilled: 1, ready: false, certification: None,
    });
    let wrong_rows = measured_index_generation(IndexedGenerationEvidence {
        generation: 2, revision: 4, writer_floor: digest, predecessor: Some(digest),
        cursor: Some("opaque"), backfilled: 1, ready: true,
        certification: Some(IndexedCertificate { rows: 2, digest }),
    });
    let missing_certificate = measured_index_generation(IndexedGenerationEvidence {
        generation: 2, revision: 4, writer_floor: digest, predecessor: Some(digest),
        cursor: Some("opaque"), backfilled: 1, ready: true, certification: None,
    });
    assert(initial && !missing_cursor && !wrong_rows && !missing_certificate); // checks measured_index_generation_rule as measured_index_generation with measured_index_generation_rules::check_generation in measured_index_boundary::generation_fields_and_complete_shard_membership_hold
}

pub fn check_shard_header() {
    let valid = measured_index_shard_header(11, 11, 63, 7);
    let foreign = measured_index_shard_header(11, 12, 63, 7);
    let wrong_slot = measured_index_shard_header(11, 11, 64, 7);
    let missing = measured_index_shard_header(11, 11, 63, 0);
    assert(valid && !foreign && !wrong_slot && !missing); // checks measured_index_shard_header_rule as measured_index_shard_header with measured_index_generation_rules::check_shard_header in measured_index_boundary::stored_keys_and_numbers_are_exact
}

pub fn check_add_shard() {
    let existing = IndexedShardTotals { members: 1, rows: u64::MAX - 2 };
    let joined = measured_index_add_shard(&existing, 2, true, true, 2);
    let duplicate = measured_index_add_shard(&existing, 0, true, true, 2);
    let overflow = measured_index_add_shard(&existing, 2, true, true, 3);
    let wrong_phase = measured_index_add_shard(&existing, 2, true, false, 2);
    assert((1u64 & (1u64 << 2u8)) == 0 && (1u64 | (1u64 << 2u8)) == 5) by(bit_vector);
    assert((1u64 & (1u64 << 0u8)) == 1) by(bit_vector);
    assert((joined matches Some(after) && after.members == 5u64 && after.rows == u64::MAX) // checks measured_index_add_shard_rule as measured_index_add_shard with measured_index_generation_rules::check_add_shard in measured_index_boundary::generation_fields_and_complete_shard_membership_hold
        && duplicate.is_none() && overflow.is_none() && wrong_phase.is_none());
}

pub fn check_complete_shards() {
    let expected = IndexedShardTotals { members: u64::MAX, rows: 77 };
    let partial = IndexedShardTotals { members: u64::MAX - 1, rows: 77 };
    let ready = measured_index_shards_complete(&expected, 64, Some(77));
    let incomplete = measured_index_shards_complete(&partial, 64, Some(77));
    let missing = measured_index_shards_complete(&expected, 63, Some(77));
    let insufficient = measured_index_shards_complete(&expected, 64, Some(78));
    assert(ready && !incomplete && !missing && !insufficient); // checks measured_index_shards_complete_rule as measured_index_shards_complete with measured_index_generation_rules::check_complete_shards in measured_index_boundary::generation_fields_and_complete_shard_membership_hold
}

pub fn check_decimal_round_trip() {
    let rendered = Some((u64::MAX, "18446744073709551615".to_owned()));
    let exact = measured_index_decimal_round_trip("18446744073709551615", &rendered);
    let aliased = measured_index_decimal_round_trip("018446744073709551615", &rendered);
    let missing = measured_index_decimal_round_trip("18446744073709551616", &None);
    proof {
        reveal_strlit("18446744073709551615");
        reveal_strlit("018446744073709551615");
    }
    assert(exact == Some(u64::MAX) && aliased.is_none() && missing.is_none()); // checks measured_index_decimal_round_trip_rule as measured_index_decimal_round_trip with measured_index_generation_rules::check_decimal_round_trip in measured_index_boundary::stored_keys_and_numbers_are_exact
}

pub fn check_root_days(digest: &str)
    requires digest_valid(digest@),
{
    let days = [IndexedDayEvidence { key: "57", rendered: Some((57, "57".to_owned())), digest }];
    let prefixed = [IndexedDayEvidence { key: "057", rendered: Some((57, "57".to_owned())), digest }];
    let invalid = [IndexedDayEvidence {
        key: "57", rendered: Some((57, "57".to_owned())), digest: "",
    }];
    let valid = measured_index_root_days(&days, 1);
    let alias = measured_index_root_days(&prefixed, 1);
    let corrupt = measured_index_root_days(&invalid, 1);
    let limit = measured_index_root_days(&days, 0);
    proof {
        reveal_strlit("57");
        reveal_strlit("057");
        reveal_strlit("");
        assert forall |i: int| 0 <= i < days@.len() implies
            measured_index_root_day_valid(&(#[trigger] days@[i])) by {
            assert(i == 0);
            assert(days@[0].rendered.unwrap().1@ == "57"@);
        }
        assert(!measured_index_root_day_valid(&prefixed@[0]));
        assert(vstd::utf8::encode_utf8(""@).len() == 0);
        assert(!measured_index_root_day_valid(&invalid@[0]));
    }
    assert(valid && !alias && !corrupt && !limit); // checks measured_index_root_days_rule as measured_index_root_days with measured_index_generation_rules::check_root_days in measured_index_boundary::stored_keys_and_numbers_are_exact
}

pub fn check_shard_key() {
    let first = measured_index_shard_key(IndexedShardKey::Root, &["3", "17"]);
    let second = measured_index_shard_key(IndexedShardKey::Calendar, &["3"]);
    proof {
        reveal_strlit("shard");
        reveal_strlit("shard-calendar");
        reveal_strlit("3");
        reveal_strlit("17");
        reveal_strlit("shard:3:17");
        reveal_strlit("shard-calendar:3");
        reveal_with_fuel(measured_index_key_fields, 4);
    }
    assert(first@ =~= "shard:3:17"@ && second@ =~= "shard-calendar:3"@); // checks measured_index_shard_key_rule as measured_index_shard_key with measured_index_generation_rules::check_shard_key in measured_index_boundary::stored_keys_and_numbers_are_exact
}

pub fn check_index_key() {
    let key = measured_index_key("series", &["3", "1", "s:2"]);
    proof {
        reveal_strlit("series");
        reveal_strlit("3");
        reveal_strlit("1");
        reveal_strlit("s:2");
        reveal_strlit("series:3:1:s:2");
        reveal_with_fuel(measured_index_key_fields, 5);
    }
    assert(key@ =~= "series:3:1:s:2"@); // checks measured_index_key_rule as measured_index_key with measured_index_generation_rules::check_index_key in measured_index_boundary::stored_keys_and_numbers_are_exact
}
}
