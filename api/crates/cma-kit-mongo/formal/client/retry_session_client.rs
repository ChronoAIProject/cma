use crate::{
    retry::rules::{
        retry_base_is_unique, retry_base_millis, retry_base_rule, retry_delay_millis,
        retry_delay_rule, Jitter,
    },
    session::rules::{barrier_database, barrier_database_rule},
    transactions::rules::{
        abort_acknowledged, abort_acknowledged_rule, confirmed_write_conflict,
        confirmed_write_conflict_rule, transaction_already_aborted,
        transaction_already_aborted_rule,
    },
};

verus! {
    pub fn check_retry_base() {
        let first = retry_base_millis(0);
        let last = retry_base_millis(usize::MAX);
        assert(first == None && last == Some(80u64)); // checks retry_base_rule as retry-base with check_retry_base in retry_delays_preserve_bounds
        assert(retry_base_rule(3, Some(40u64)));
        assert(!retry_base_rule(4, Some(40u64)));
    }

    pub fn check_retry_delay() {
        proof {
            assert(retry_base_rule(usize::MAX, Some(80u64)));
            assert(retry_base_rule(4, Some(80u64)));
            assert(retry_base_rule(0, None));
            let maximum = choose |base: Option<u64>| retry_base_rule(usize::MAX, base);
            let cap = choose |base: Option<u64>| retry_base_rule(4, base);
            let first = choose |base: Option<u64>| retry_base_rule(0, base);
            retry_base_is_unique(usize::MAX, maximum, Some(80u64));
            retry_base_is_unique(4, cap, Some(80u64));
            retry_base_is_unique(0, first, None);
        }
        let random = retry_delay_millis(usize::MAX, Jitter::RotatedRandom(31));
        let counter = retry_delay_millis(4, Jitter::Counter(15));
        assert(random == 95 && counter == 87); // checks retry_delay_rule as retry-delay with check_retry_delay in retry_delays_preserve_bounds
        assert(retry_delay_rule(0, Jitter::Counter(u64::MAX), 0));
        assert(!retry_delay_rule(4, Jitter::RotatedRandom(31), 96));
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
        let plain = abort_acknowledged(false, false, true);
        let labelled = abort_acknowledged(false, true, true);
        assert(plain && !labelled); // checks abort_acknowledged_rule as abort-acknowledgment with check_abort_acknowledgment in abort_and_conflict_classification
        assert(abort_acknowledged_rule(true, false, true, false));
    }

    pub fn check_already_aborted() {
        let confirmed = transaction_already_aborted(DriverCodeSource::Command(251), false);
        let unknown = transaction_already_aborted(DriverCodeSource::Command(251), true);
        assert(confirmed && !unknown); // checks transaction_already_aborted_rule as already-aborted with check_already_aborted in abort_and_conflict_classification
        assert(!transaction_already_aborted_rule(DriverCodeSource::Write(251), false, true));
    }
}
