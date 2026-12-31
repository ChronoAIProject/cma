use cma_core_store::confirmed_write::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_a_written_answer_is_committed(old: u8, new: u8, record: u16) {
        let kept = attempted_round::<u8, u16, bool>(Ok(Attempted::Kept(old)));
        let written = attempted_round::<u8, u16, bool>(Ok(Attempted::Written { answer: new, record }));
        let failed = attempted_round::<u8, u16, bool>(Err(true));
        assert(kept == RoundStep::<u8, u16, bool>::Keep(old) && written == RoundStep::<u8, u16, bool>::Commit { answer: new, record } && failed == RoundStep::<u8, u16, bool>::Unsent(true)); // checks attempted_round_rule with confirmed_write_client::only_a_written_answer_is_committed in confirmed_write::only_a_written_answer_is_committed
    }

    pub fn a_lost_commit_is_read_at_its_own_time(time: u64, error: u8) {
        let timed = lost_commit_readback(Some(time), error);
        let untimed = lost_commit_readback::<u64, u8>(None, error);
        assert(timed == Readback::<u64, u8>::At { time, error } && untimed == Readback::<u64, u8>::Untimed(error)); // checks lost_commit_readback_rule with confirmed_write_client::a_lost_commit_is_read_at_its_own_time in confirmed_write::a_lost_commit_is_read_at_its_own_time
    }

    pub fn only_a_transient_failure_is_repeated(error: u8, refusal: u16) {
        let lost = unsent_write_step::<u16, u8>(UnsentWrite::Driver { transient: true, error });
        let failed = unsent_write_step::<u16, u8>(UnsentWrite::Driver { transient: false, error });
        let unstarted = unsent_write_step::<u16, u8>(UnsentWrite::NotStarted { transient: true, error });
        let refused = unsent_write_step::<u16, u8>(UnsentWrite::Refused(refusal));
        let ghost again = lost.end == UnsentEnd::<u16, u8>::Again(error) && unstarted.end == lost.end;
        let ghost kept = failed.end == UnsentEnd::<u16, u8>::Unavailable(error) && refused.end == UnsentEnd::<u16, u8>::Refused(refusal);
        let ghost aborted = lost.abort && failed.abort && refused.abort && !unstarted.abort;
        assert(again && kept && aborted); // checks unsent_write_step_rule with confirmed_write_client::only_a_transient_failure_is_repeated in confirmed_write::only_a_transient_failure_is_repeated
    }
}
