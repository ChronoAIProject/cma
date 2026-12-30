pub use validation::*;

verus! {

pub open spec fn browser_idle_rule(state: BrowserState, result: &BrowserObservation) -> bool {
    &&& result.state == state
    &&& result.location@ == "Blank page"@
    &&& result.address.is_none() && result.context_id.is_none() && result.frame.is_none()
    &&& result.observers == 0 && result.captures == 0 && result.bytes == 0
    &&& result.min_interval_ms == 1000 && result.fresh_for_ms == 3000
    &&& result.max_frame_bytes == 262144 && result.max_observers == 16
}

}
