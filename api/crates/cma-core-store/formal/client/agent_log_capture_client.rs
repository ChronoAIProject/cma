use cma_core_store::agent_log_segments::capture::rules::capture_snapshot_rule;
use cma_core_store::agent_log_segments::capture::rules::capture_snapshot_answers_once;
use cma_core_store::agent_log_segments::capture::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_raw_session_never_captures_a_transaction() {
    let snapshot = permits_session(CaptureMode::Snapshot);
    let export = permits_session(CaptureMode::PrivacyExport);
    let raw = permits_session(CaptureMode::Transaction);
    assert(snapshot && export && !raw); // checks capture_mode_rule with agent_log_capture_client::a_raw_session_never_captures_a_transaction in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn an_export_needs_a_segmented_log(format: u64) {
    let refused = capture_source(CaptureMode::PrivacyExport, None::<&u64>);
    let export = capture_source(CaptureMode::PrivacyExport, Some(&format));
    let legacy = capture_source(CaptureMode::Snapshot, None::<&u64>);
    let segmented = capture_source(CaptureMode::Snapshot, Some(&format));
    let transaction = capture_source(CaptureMode::Transaction, Some(&format));
    assert(refused is Refused && export is Export && legacy is Legacy && segmented is Segmented && transaction is Segmented); // checks capture_source_rule with agent_log_capture_client::an_export_needs_a_segmented_log in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

struct Session {
    id: u64,
}

fn same_session(left: &Session, right: &Session) -> (same: bool)
    ensures same == (left.id == right.id),
{
    left.id == right.id
}

pub fn points_stay_in_their_snapshot(database: &str, other: &str)
    requires database@ != other@,
{
    let own = Session { id: 1 };
    let foreign = Session { id: 2 };
    let at = Some((7u32, 1u32));
    let same = snapshot_matches(CaptureMode::Snapshot, SnapshotStamp { session: &own, time: at, database },
        SnapshotStamp { session: &own, time: at, database }, same_session);
    let export = snapshot_matches(CaptureMode::PrivacyExport, SnapshotStamp { session: &own, time: at, database },
        SnapshotStamp { session: &own, time: at, database }, same_session);
    let session = snapshot_matches(CaptureMode::Snapshot, SnapshotStamp { session: &own, time: at, database },
        SnapshotStamp { session: &foreign, time: at, database }, same_session);
    let later = snapshot_matches(CaptureMode::Snapshot, SnapshotStamp { session: &own, time: at, database },
        SnapshotStamp { session: &own, time: Some((7u32, 2u32)), database }, same_session);
    let unpinned = snapshot_matches(CaptureMode::Snapshot, SnapshotStamp { session: &own, time: None, database },
        SnapshotStamp { session: &own, time: None, database }, same_session);
    let moved = snapshot_matches(CaptureMode::Snapshot, SnapshotStamp { session: &own, time: at, database },
        SnapshotStamp { session: &own, time: at, database: other }, same_session);
    assert(same && !export && !session && !later && !unpinned && !moved); // checks capture_snapshot_rule with agent_log_capture_client::points_stay_in_their_snapshot in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn a_transaction_capture_stays_in_its_database(database: &str, other: &str)
    requires database@ != other@,
{
    let same = database_matches(database, database);
    let moved = database_matches(database, other);
    assert(same && !moved); // checks capture_database_rule with agent_log_capture_client::a_transaction_capture_stays_in_its_database in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn only_an_export_limits_the_head() {
    let standard = head_limit(CaptureLimit::Standard);
    let export = head_limit(CaptureLimit::Export);
    let preview = head_limit(CaptureLimit::Preview);
    assert(standard is None && export == Some((1024i64, 8388608i64)) && preview is None); // checks capture_head_limit_rule with agent_log_capture_client::only_an_export_limits_the_head in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn each_capture_has_its_tail_limit() {
    let standard = tail_limit(CaptureLimit::Standard, 5, StorageLimits { entries: 90, bytes: 900, preview_bytes: 70 });
    let export = tail_limit(CaptureLimit::Export, 5, StorageLimits { entries: 90, bytes: 900, preview_bytes: 70 });
    let preview = tail_limit(CaptureLimit::Preview, 5, StorageLimits { entries: 90, bytes: 900, preview_bytes: 70 });
    assert(standard == (90i64, 900i64) && export == (5i64, 8388608i64) && preview == (5i64, 70i64)); // checks capture_tail_limit_rule with agent_log_capture_client::each_capture_has_its_tail_limit in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn only_a_standard_capture_uses_a_certificate() {
    let standard = uses_certificate(CaptureLimit::Standard, true);
    let disabled = uses_certificate(CaptureLimit::Standard, false);
    let export = uses_certificate(CaptureLimit::Export, true);
    let preview = uses_certificate(CaptureLimit::Preview, true);
    assert(standard && !disabled && !export && !preview); // checks capture_certificate_rule with agent_log_capture_client::only_a_standard_capture_uses_a_certificate in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

pub fn an_empty_log_has_no_latest_row() {
    let empty = reads_latest(0);
    let first = reads_latest(1);
    assert(!empty && first); // checks capture_latest_rule with agent_log_capture_client::an_empty_log_has_no_latest_row in agent_log_capture::a_capture_reads_its_source_within_its_own_bounds
}

proof fn snapshot_matches_returns_one_answer<'a, S, F: Fn(&'a S, &'a S) -> bool>(
    mode: CaptureMode,
    captured: &SnapshotStamp<'a, S>,
    current: &SnapshotStamp<'a, S>,
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        capture_snapshot_answers_once(mode, captured, current, equal),
        capture_snapshot_rule(mode, captured, current, equal, answer),
        capture_snapshot_rule(mode, captured, current, equal, alternative),
    ensures
        answer == alternative,
{
}

}
