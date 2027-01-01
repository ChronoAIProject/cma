use cma_core_store::agent_log_storage::inactivity::audit::rules::log_audit_resume_rule;
use cma_core_store::agent_log_storage::inactivity::audit::rules::log_audit_resume_answers_once;
use cma_core_store::agent_log_storage::inactivity::audit::rules::log_audit_measured_rule;
use cma_core_store::agent_log_storage::inactivity::audit::rules::log_audit_measured_answers_once;
use cma_core_store::agent_log_storage::inactivity::audit::rules::*;
use vstd::prelude::*;

verus! {

fn stored_now() -> (digest: Result<Option<[u8; 1]>, u8>)
    ensures digest matches Ok(Some(found)) && found@ =~= seq![7u8],
{
    Ok(Some([7]))
}

fn removed() -> (digest: Result<Option<[u8; 1]>, u8>)
    ensures digest matches Ok(None),
{
    Ok(None)
}

fn damaged() -> (digest: Result<Option<[u8; 1]>, u8>)
    ensures digest matches Err(error) && error == 3,
{
    Err(3)
}

pub fn only_the_exact_stored_proof_resumes(tag: &[u8; 1], stale: &[u8; 1])
    requires tag@[0] == 7, stale@[0] == 6,
{
    let resumed = resumes_audit((2, 4), (2, 4), Some(tag), stored_now);
    let changed = resumes_audit((2, 4), (2, 4), Some(stale), stored_now);
    let untagged = resumes_audit((2, 4), (2, 4), None, stored_now);
    let gone = resumes_audit((2, 4), (2, 4), Some(tag), removed);
    let bare = resumes_audit((2, 4), (2, 4), None, removed);
    let refused = resumes_audit((2, 4), (2, 4), Some(tag), damaged);
    let revised = resumes_audit((1, 4), (2, 4), Some(tag), damaged);
    let appended = resumes_audit((2, 3), (2, 4), Some(tag), damaged);
    proof {
        assert(forall|found: [u8; 1]| found@.len() == 1 && found@[0] == 7 ==> #[trigger] found@ =~= tag@);
    }
    let ghost current = resumed == Ok::<bool, u8>(true) && changed == Ok::<bool, u8>(false) && untagged == Ok::<bool, u8>(false)
        && gone == Ok::<bool, u8>(false) && bare == Ok::<bool, u8>(true) && refused == Err::<bool, u8>(3);
    let ghost exact = current && revised == Ok::<bool, u8>(false) && appended == Ok::<bool, u8>(false);
    assert(exact); // checks log_audit_resume_rule with legacy_log_audit_client::only_the_exact_stored_proof_resumes in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn only_a_certified_audit_answers() {
    let missing = activity_proof(None::<(u64, AuditState)>);
    let pending = activity_proof(Some((7u64, AuditState::Pending)));
    let limited = activity_proof(Some((7u64, AuditState::ByteLimit)));
    let certified = activity_proof(Some((7u64, AuditState::Certified)));
    assert(missing is Missing && pending is Preparing && limited is ByteLimit && certified == ActivityProof::Read(7u64)); // checks log_audit_activity_rule with legacy_log_audit_client::only_a_certified_audit_answers in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn an_audit_needs_a_bounded_log() {
    let first = permits_audit(1, 9);
    let last = permits_audit(9, 9);
    let empty = permits_audit(0, 9);
    let long = permits_audit(10, 9);
    assert(first && last && !empty && !long); // checks log_audit_head_rule with legacy_log_audit_client::an_audit_needs_a_bounded_log in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn a_finished_audit_is_not_repeated() {
    let start = audit_step(None::<(u64, AuditState)>);
    let resume = audit_step(Some((7u64, AuditState::Pending)));
    let certified = audit_step(Some((8u64, AuditState::Certified)));
    let limited = audit_step(Some((9u64, AuditState::ByteLimit)));
    assert(start is Start && resume == AuditStep::Resume(7u64) && certified == AuditStep::Finished(8u64) && limited == AuditStep::Finished(9u64)); // checks log_audit_step_rule with legacy_log_audit_client::a_finished_audit_is_not_repeated in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn a_large_tail_is_not_downloaded() {
    let fits = reads_stored_proof(Some(40), 40);
    let large = reads_stored_proof(Some(41), 40);
    let empty = reads_stored_proof(None, 40);
    assert(fits && !large && empty); // checks log_audit_proof_read_rule with legacy_log_audit_client::a_large_tail_is_not_downloaded in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn position_zero_names_no_row() {
    let none = audited_position(0);
    let first = audited_position(1);
    assert(none is None && first == Some(1u64)); // checks log_audit_position_rule with legacy_log_audit_client::position_zero_names_no_row in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn measured_rows_have_no_gap() {
    let next = next_size_row(4, Some(5));
    let gap = next_size_row(4, Some(6));
    let absent = next_size_row(4, None);
    let end = next_size_row(u64::MAX, Some(0));
    assert(next == Some(5u64) && gap is None && absent is None && end is None); // checks log_audit_size_row_rule with legacy_log_audit_client::measured_rows_have_no_gap in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn a_page_is_the_longest_run_that_fits() {
    let sizes = [30usize, 50, 21];
    let page = audit_page(&sizes, 100);
    let large = audit_page(&sizes, 29);
    let none: [usize; 0] = [];
    let empty = audit_page(&none, 100);
    proof {
        reveal_with_fuel(measured_bytes, 4);
        assert(sizes@.take(1).drop_last() =~= Seq::<usize>::empty());
        assert(sizes@.take(2).drop_last() =~= sizes@.take(1));
        assert(sizes@.take(3).drop_last() =~= sizes@.take(2));
        assert(measured_bytes(sizes@.take(1)) == 30);
        assert(measured_bytes(sizes@.take(2)) == 80);
        assert(measured_bytes(sizes@.take(3)) == 101);
    }
    assert(page == AuditPage::Rows(2) && large is TooLarge && empty == AuditPage::Rows(0)); // checks log_audit_page_rule with legacy_log_audit_client::a_page_is_the_longest_run_that_fits in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn a_page_starts_after_the_last_audited_row() {
    let page = page_interval(4, 3);
    let empty = page_interval(4, 0);
    let end = page_interval(u64::MAX, 1);
    assert(page == Some((5u64, 7u64)) && empty is None && end is None); // checks log_audit_interval_rule with legacy_log_audit_client::a_page_starts_after_the_last_audited_row in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn an_audit_is_certified_at_its_head() {
    let done = finishes_audit(9, 9);
    let open = finishes_audit(8, 9);
    let beyond = finishes_audit(10, 9);
    assert(done && !open && !beyond); // checks log_audit_finish_rule with legacy_log_audit_client::an_audit_is_certified_at_its_head in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn progress_needs_its_exact_agent_row() {
    let saved = progress_saved(1);
    let lost = progress_saved(0);
    let many = progress_saved(2);
    assert(saved && !lost && !many); // checks log_audit_save_rule with legacy_log_audit_client::progress_needs_its_exact_agent_row in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn a_row_is_charged_before_its_download() {
    let left = anchor_allowance(100, 40);
    let all = anchor_allowance(40, 40);
    let short = anchor_allowance(39, 40);
    assert(left == Some(60usize) && all == Some(0usize) && short is None); // checks log_audit_allowance_rule with legacy_log_audit_client::a_row_is_charged_before_its_download in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

fn same(left: &u64, right: &u64) -> (equal: bool)
    ensures equal == (*left == *right),
{
    *left == *right
}

pub fn a_download_matches_its_measurement() {
    let page = measured_row(40, 40, None::<(&u64, &u64)>, same);
    let changed = measured_row(41, 40, None::<(&u64, &u64)>, same);
    let anchor = measured_row(40, 40, Some((&7, &7)), same);
    let damaged = measured_row(40, 40, Some((&7, &8)), same);
    let resized = measured_row(41, 40, Some((&7, &7)), same);
    assert(page && !changed && anchor && !damaged && !resized); // checks log_audit_measured_rule with legacy_log_audit_client::a_download_matches_its_measurement in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn an_audited_row_has_its_owner_and_position() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
        assert("agent"@[0] != "other"@[0]);
    }
    let own = audited_row("agent", "agent", 5, 5);
    let foreign = audited_row("other", "agent", 5, 5);
    let later = audited_row("agent", "agent", 6, 5);
    assert(own && !foreign && !later); // checks log_audit_row_rule with legacy_log_audit_client::an_audited_row_has_its_owner_and_position in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

pub fn stored_progress_keeps_its_history(own: &[u8], foreign: &[u8], tail: &[u8], zero: &[u8])
    requires own@ != foreign@, tail@.len() == 1, tail@[0] == 7, forall|i: int| 0 <= i < zero@.len() ==> zero@[i] == 0,
{
    let partial = StoredAudit { revision: 2, head: 9, through: 4, bytes: 30, lineage: own, tail, state: AuditState::Pending };
    let other = StoredAudit { revision: 2, head: 9, through: 4, bytes: 30, lineage: foreign, tail, state: AuditState::Pending };
    let fresh = StoredAudit { revision: 2, head: 9, through: 0, bytes: 0, lineage: own, tail: zero, state: AuditState::Pending };
    let hashed = StoredAudit { revision: 2, head: 9, through: 0, bytes: 0, lineage: own, tail, state: AuditState::Pending };
    let short = StoredAudit { revision: 2, head: 9, through: 4, bytes: 30, lineage: own, tail, state: AuditState::Certified };
    let kept = stored_audit_valid(&partial, own, (2, 9), (15, 90));
    let exchanged = stored_audit_valid(&other, own, (2, 9), (15, 90));
    let started = stored_audit_valid(&fresh, own, (2, 9), (15, 90));
    let damaged = stored_audit_valid(&hashed, own, (2, 9), (15, 90));
    let certified = stored_audit_valid(&short, own, (2, 9), (15, 90));
    assert(kept && !exchanged && started && !damaged && !certified); // checks log_audit_progress_rule with legacy_log_audit_client::stored_progress_keeps_its_history in agent_log_legacy_audit::an_audit_reads_one_bounded_page_at_a_time
}

proof fn measured_row_returns_one_answer<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    size: usize,
    measured: usize,
    digests: Option<(&'a D, &'a D)>,
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        log_audit_measured_answers_once(size, measured, digests, equal),
        log_audit_measured_rule(size, measured, digests, equal, answer),
        log_audit_measured_rule(size, measured, digests, equal, alternative),
    ensures
        answer == alternative,
{
}

proof fn resumes_audit_returns_one_answer<const N: usize, E, F: FnOnce() -> Result<Option<[u8; N]>, E>>(
    stored: (u64, u64),
    current: (u64, u64),
    tag: Option<&[u8; N]>,
    digest: F,
    answer: Result<bool, E>,
    alternative: Result<bool, E>,
)
    requires
        log_audit_resume_answers_once(stored, current, digest),
        log_audit_resume_rule(stored, current, tag, digest, answer),
        log_audit_resume_rule(stored, current, tag, digest, alternative),
    ensures
        answer == alternative,
{
}

pub fn a_new_audit_is_read_back_as_valid(revision: u64, head: u64, lineage: &[u8])
    requires 0 < head <= 1000, lineage@.len() == 32,
{
    let start = audit_start::<32>((revision, head));
    let stored = StoredAudit { revision: start.revision, head: start.head, through: start.through, bytes: start.bytes, lineage, tail: start.tail.as_slice(), state: start.state };
    let valid = stored_audit_valid(&stored, lineage, (revision, head), (1000, 4096));
    assert(valid && start.head == head && start.through == 0 && start.state is Pending); // checks log_audit_start_rule with legacy_log_audit_client::a_new_audit_is_read_back_as_valid in agent_log_legacy_audit::progress_follows_the_exact_stored_proof
}

}
