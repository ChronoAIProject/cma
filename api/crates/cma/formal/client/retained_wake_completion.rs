use maintenance_producer::wake_rule::{retained_wake_completion, RetainedWakeCompletion};
use vstd::prelude::*;

verus! {

fn check_retained_wake_completion(armed: Option<u64>, timer: u64, waiting: bool) {
    let same = |left: u64, right: u64| -> (answer: bool)
        ensures answer == (left == right)
    { left == right };
    proof {
        assert(forall |first: bool, second: bool, left: u64, right: u64|
            same.ensures((left, right), first) && same.ensures((left, right), second) ==> first == second);
    }
    proof {
        if let Some(current) = armed {
            assert(same.ensures((current, timer), current == timer));
            assert((exists |identity: bool| same.ensures((current, timer), identity) && identity)
                == (current == timer));
        }
    }
    let completion = retained_wake_completion(armed, timer, waiting, same);
    let ghost exact = armed == Some(timer);
    let ghost preserves = (completion is KeepPending) == !exact
        && (completion is Consume) == (exact && !waiting)
        && (completion is ConsumeAndRequest) == (exact && waiting);
    assert(preserves); // checks retained_wake_completion_rule with check_retained_wake_completion in sandbox::live_agents::recovery::retry_wake::tests::only_the_original_elapsed_timer_consumes_or_wakes
}

}
