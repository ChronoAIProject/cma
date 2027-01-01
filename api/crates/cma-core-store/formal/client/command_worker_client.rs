use cma_core_store::agent_commands::command_worker::rules::{
    next_worker_step, observed_lifetime, readback_source, scan_is_full, scanned_row,
    worker_session, ChangeKind, JoinedLease, NextWorkerStep, ReadbackSource, RowRead, ScannedRow,
    WorkerEnd, WorkerSession,
};
use vstd::prelude::*;

verus! {
    pub fn a_lease_change_needs_no_permit(has_member: bool) {
        let claim = worker_session(ChangeKind::Claim, has_member);
        let renew = worker_session(ChangeKind::Renew, has_member);
        let release = worker_session(ChangeKind::Release, has_member);
        let reject = worker_session(ChangeKind::Reject, has_member);
        let reconcile = worker_session(ChangeKind::Reconcile, has_member);
        assert((claim == WorkerSession::WithoutPermit) == has_member && renew == claim && release == claim && reject == WorkerSession::Admitted && reconcile == WorkerSession::Admitted); // checks worker_session_rule with command_worker_client::a_lease_change_needs_no_permit in command_worker::a_lease_change_needs_no_permit
    }

    pub fn an_unknown_change_is_answered_only_when_stored(conflict: bool, reconciling: bool, transient: bool, stored: bool) {
        let refused = next_worker_step(WorkerEnd::Refused { conflict, reconciling });
        let driver = next_worker_step(WorkerEnd::Driver { transient });
        let aborted = next_worker_step(WorkerEnd::CommitAborted);
        let failed = next_worker_step(WorkerEnd::CommitFailed);
        let unknown = next_worker_step(WorkerEnd::CommitUnknown { stored });
        assert((refused == NextWorkerStep::AfterYield) == (conflict && reconciling) && (refused == NextWorkerStep::Refuse) == !(conflict && reconciling) && (driver == NextWorkerStep::AfterYield) == transient && (driver == NextWorkerStep::Unavailable) == !transient && aborted == NextWorkerStep::AtOnce && failed == NextWorkerStep::Unavailable && (unknown == NextWorkerStep::Answer) == stored && (unknown == NextWorkerStep::Unavailable) == !stored); // checks worker_attempt_rule with command_worker_client::an_unknown_change_is_answered_only_when_stored in command_worker::an_unknown_change_is_answered_only_when_stored
    }

    pub fn a_block_is_confirmed_by_its_own_row(has_command: bool, blocked: bool) {
        let source = readback_source(has_command, blocked);
        assert((source == ReadbackSource::Block) == (has_command && blocked) && (source == ReadbackSource::Receipt) == !(has_command && blocked)); // checks readback_source_rule with command_worker_client::a_block_is_confirmed_by_its_own_row in command_worker::a_block_is_confirmed_by_its_own_row
    }

    pub fn a_scan_ends_at_its_limit(examined: u16, limit: u16) {
        let full = scan_is_full(examined, limit);
        assert(full == (examined == limit)); // checks full_scan_rule with command_worker_client::a_scan_ends_at_its_limit in command_worker::a_scan_ends_at_its_limit
    }

    pub fn a_loss_without_a_receipt_is_recorded(valid: bool) {
        let plain = scanned_row(RowRead::Command, None);
        let lost = scanned_row(RowRead::Command, Some(valid));
        let damaged = scanned_row(RowRead::Damaged, Some(valid));
        let refused = scanned_row(RowRead::Refused, None);
        assert(plain == ScannedRow::Return && (lost == ScannedRow::Return) == valid && (lost == ScannedRow::Record) == !valid && damaged == ScannedRow::Record && refused == ScannedRow::Refuse); // checks scanned_row_rule with command_worker_client::a_loss_without_a_receipt_is_recorded in command_worker::a_loss_without_a_receipt_is_recorded
    }

    pub fn an_ended_lease_names_no_owner(expires_at: i64, joined: usize) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let live = observed_lifetime(1, Some(JoinedLease { agent: "a", expires_at }), "a", 1_000);
        let other = observed_lifetime(1, Some(JoinedLease { agent: "b", expires_at }), "a", 1_000);
        let several = observed_lifetime(joined, Some(JoinedLease { agent: "a", expires_at: 1_500 }), "a", 1_000);
        let missing = observed_lifetime(joined, None, "a", 1_000);
        let too_long = observed_lifetime(1, Some(JoinedLease { agent: "a", expires_at: i64::MAX }), "a", -1);
        assert(other is None && missing is None && too_long is None && several == (if joined == 1 { Some(500u64) } else { None }) && (expires_at <= 1_000 ==> live is None) && (expires_at > 1_000 ==> live == Some((expires_at - 1_000) as u64))); // checks observed_lifetime_rule with command_worker_client::an_ended_lease_names_no_owner in command_worker::an_ended_lease_names_no_owner
    }
}
