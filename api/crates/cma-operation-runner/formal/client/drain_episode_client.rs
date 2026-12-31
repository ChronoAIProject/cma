use cma_operation_runner::drain_episode::{drain_completion_label, drain_deadline, DrainDeadline};

verus! {

pub fn check_drain_deadline(process_span_ns: i128) {
    let selected = drain_deadline(process_span_ns);
    let past = drain_deadline(-1);
    let short = drain_deadline(4_000_000_000);
    let tie = drain_deadline(23_000_000_000);
    let late = drain_deadline(23_000_000_001);
    let ghost exact = (selected is EpisodeCap) <==> process_span_ns > 23_000_000_000;
    assert(exact && past is Process && short is Process && tie is Process && late is EpisodeCap); // checks drain_deadline_result with check_drain_deadline in drain_episode::uses_the_exact_earlier_drain_deadline
}

pub fn check_drain_completion_label<T, E>(result: &Result<T, E>) {
    let label = drain_completion_label(result);
    let success = drain_completion_label(&Ok::<u8, u8>(17));
    let failure = drain_completion_label(&Err::<u8, u8>(41));
    let ghost exact = (result is Ok ==> label@ == "complete"@) && (result is Err ==> label@ == "incomplete"@);
    assert(exact && success@ == "complete"@ && failure@ == "incomplete"@); // checks drain_completion_label_result with check_drain_completion_label in drain_episode::labels_follow_the_observed_completion
}

}
