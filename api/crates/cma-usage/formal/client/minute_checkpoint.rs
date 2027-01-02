use cma_usage::sandbox_usage::minute_checkpoint::{minute_record_at, paced_cutoff, CheckpointWatermark};
use vstd::prelude::*;

verus! {

pub fn check_paced_cutoff() {
    let midnight = paced_cutoff(86_400, 0);
    assert(midnight == Some(86_400));
    let phase_reached = paced_cutoff(77, 17);
    assert(phase_reached == Some(60));
    let early = paced_cutoff(76, 17);
    assert(early == None);
    let catch_up = paced_cutoff(120, 17);
    assert(catch_up == Some(60)); // checks paced_cutoff_rule as usage_minute_phase with check_paced_cutoff in sandbox_usage::minute_checkpoint::tests::minute_checkpoint_refuses_replayed_cutoff_and_does_not_backdate_baseline
    let next = paced_cutoff(137, 17);
    assert(next == Some(120));
    let invalid = paced_cutoff(119, 60);
    assert(invalid == None);
}

pub fn check_minute_record() {
    let ready = minute_record_at(73, 60, 0, Some(CheckpointWatermark {
        at: 59, source_sequence: 3, source_revision: 11,
    }), (3, 11));
    assert(ready == Some(60));
    let replay = minute_record_at(97, 60, 0, Some(CheckpointWatermark {
        at: 60, source_sequence: 3, source_revision: 11,
    }), (3, 11));
    assert(replay.is_none()); // checks minute_record_rule as usage_minute_record with check_minute_record in sandbox_usage::minute_checkpoint::tests::minute_checkpoint_refuses_replayed_cutoff_and_does_not_backdate_baseline
    let rebaseline = minute_record_at(97, 60, 0, Some(CheckpointWatermark {
        at: 59, source_sequence: 3, source_revision: 10,
    }), (3, 11));
    assert(rebaseline == Some(97));
    let future = minute_record_at(119, 120, 0, None, (3, 11));
    assert(future.is_none());
}

pub fn check_general_minute(now: u64, cutoff: u64, saved: CheckpointWatermark) {
    let result = minute_record_at(now, cutoff, 0, Some(saved), (saved.source_sequence, saved.source_revision));
    if let Some(at) = result {
        assert(saved.at < at <= now);
        assert(at == cutoff && at % 60 == 0);
    }
}

}
