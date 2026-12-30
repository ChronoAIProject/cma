use crate::{
    retry::rules::{
        bit_at, retry_base_millis, retry_base_rule, retry_base_value, retry_delay_millis,
        retry_delay_rule, retry_plan, retry_plan_rule, rotated_nibble, rotated_nibble_rule,
        source_bit, Jitter,
    },
    session::rules::{barrier_database, barrier_database_rule},
    transactions::rules::{
        abort_acknowledged, abort_acknowledged_rule, confirmed_write_conflict,
        confirmed_write_conflict_rule, transaction_already_aborted,
        transaction_already_aborted_rule, AbortReplyValue,
    },
};

use vstd::arithmetic::power::pow;

verus! {
    pub fn check_retry_base() {
        proof { reveal_with_fuel(pow, 4); }
        let first = retry_base_millis(0);
        let last = retry_base_millis(usize::MAX);
        assert(first == None && last == Some(80u64)); // checks retry_base_rule as retry-base with check_retry_base in retry_delays_preserve_bounds
        assert(retry_base_rule(3, Some(40u64)));
        assert(!retry_base_rule(4, Some(40u64)));
    }

    pub fn check_retry_delay() {
        proof {
            reveal_with_fuel(pow, 4);
            assert(retry_base_value(4) == Some(80u64));
            assert(retry_base_value(0) == None);
        }
        let random = retry_delay_millis(4, Jitter::RandomSeed(u64::MAX));
        let counter = retry_delay_millis(4, Jitter::Counter(15));
        proof {
            let addition = (random - 80) as u64;
            assert(rotated_nibble_rule(u64::MAX, 4, addition));
            assert(source_bit(4, 0) == 60 && source_bit(4, 1) == 61
                && source_bit(4, 2) == 62 && source_bit(4, 3) == 63);
            assert(bit_at(u64::MAX, 60) == 1 && bit_at(u64::MAX, 61) == 1
                && bit_at(u64::MAX, 62) == 1 && bit_at(u64::MAX, 63) == 1) by(bit_vector);
            assert_sample_bit(u64::MAX, 4, addition, 0);
            assert_sample_bit(u64::MAX, 4, addition, 1);
            assert_sample_bit(u64::MAX, 4, addition, 2);
            assert_sample_bit(u64::MAX, 4, addition, 3);
            assert(addition == 15) by(bit_vector) requires
                addition < 16,
                bit_at(addition, 0) == 1,
                bit_at(addition, 1) == 1,
                bit_at(addition, 2) == 1,
                bit_at(addition, 3) == 1;
        }
        assert(random == 95 && counter == 87); // checks retry_delay_rule as retry-delay with check_retry_delay in retry_delays_preserve_bounds
        assert(retry_delay_rule(0, Jitter::Counter(u64::MAX), 0));
        assert(!retry_delay_rule(4, Jitter::RandomSeed(u64::MAX), 96));
    }

    proof fn assert_sample_bit(seed: u64, attempt: usize, nibble: u64, bit: u64)
        requires rotated_nibble_rule(seed, attempt, nibble), bit < 4
        ensures bit_at(nibble, bit) == bit_at(seed, source_bit(attempt, bit))
    {
    }

    pub fn check_rotate(seed: u64, attempt: usize) {
        let selected = rotated_nibble(seed, attempt);
        assert(selected < 16); // checks rotated_nibble_rule as rotated-nibble with check_rotate in retry_delays_preserve_bounds
        let nibble = rotated_nibble(1, 1);
        proof {
            assert(source_bit(1, 0) == 63 && source_bit(1, 1) == 0
                && source_bit(1, 2) == 1 && source_bit(1, 3) == 2);
            assert(bit_at(1, 63) == 0 && bit_at(1, 0) == 1
                && bit_at(1, 1) == 0 && bit_at(1, 2) == 0) by(bit_vector);
            assert_sample_bit(1, 1, nibble, 0);
            assert_sample_bit(1, 1, nibble, 1);
            assert_sample_bit(1, 1, nibble, 2);
            assert_sample_bit(1, 1, nibble, 3);
        }
        assert(nibble == 2) by(bit_vector) requires
            nibble < 16,
            bit_at(nibble, 0) == 0,
            bit_at(nibble, 1) == 1,
            bit_at(nibble, 2) == 0,
            bit_at(nibble, 3) == 0;
    }

    pub fn check_retry_plan() {
        let initial = retry_plan(0);
        let retry = retry_plan(4);
        assert(initial == None && retry == Some(4usize)); // checks retry_plan_rule as retry-plan with check_retry_plan in contention_backoff_skips_first_attempt
        assert(!retry_plan_rule(4, Some(5usize)));
    }

    pub fn check_barrier_database() {
        let admin = barrier_database("admin");
        let config = barrier_database("config");
        let application = barrier_database("fixture");
        proof {
            reveal_strlit("admin");
            reveal_strlit("local");
            reveal_strlit("config");
            reveal_strlit("fixture");
        }
        assert(!admin && !config && application); // checks barrier_database_rule as barrier-database with check_barrier_database in snapshot_session_binds_one_application_database
        assert(!barrier_database_rule("local", true));
    }

    pub fn check_write_conflict() {
        let write = confirmed_write_conflict(DriverCodeSource::Write(112), true);
        let concern = confirmed_write_conflict(DriverCodeSource::WriteConcern(112), true);
        assert(write && !concern); // checks confirmed_write_conflict_rule as confirmed-write-conflict with check_write_conflict in abort_and_conflict_classification
        assert(!confirmed_write_conflict_rule(DriverCodeSource::Command(112), false, true));
    }

    pub fn check_abort_acknowledgment() {
        let plain = abort_acknowledged(false, false, AbortReplyValue::DoubleBits(0x3ff0_0000_0000_0000));
        let labelled = abort_acknowledged(false, true, AbortReplyValue::Int64(1));
        let two = abort_acknowledged(false, false, AbortReplyValue::DoubleBits(0x4000_0000_0000_0000));
        assert(plain && !labelled && !two); // checks abort_acknowledged_rule as abort-acknowledgment with check_abort_acknowledgment in abort_and_conflict_classification
        assert(abort_acknowledged_rule(true, false, AbortReplyValue::Int32(1), false));
        assert(!abort_acknowledged_rule(false, false, AbortReplyValue::Other, true));
    }

    pub fn check_already_aborted() {
        let confirmed = transaction_already_aborted(DriverCodeSource::Command(251), false);
        let unknown = transaction_already_aborted(DriverCodeSource::Command(251), true);
        assert(confirmed && !unknown); // checks transaction_already_aborted_rule as already-aborted with check_already_aborted in abort_and_conflict_classification
        assert(!transaction_already_aborted_rule(DriverCodeSource::Write(251), false, true));
    }
}
