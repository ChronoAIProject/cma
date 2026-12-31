verus! {
pub open spec fn provenance_durable_rule(activated: bool, progress: DurableProgress, result: BackfillAction) -> bool {
    match result {
        BackfillAction::LegacyScan => !activated && progress is Inactive,
        BackfillAction::Durable { wait_seconds } =>
            ((progress is Advanced) && wait_seconds == 0)
            || ((progress is Busy) && wait_seconds == 5)
            || ((progress is SweepFinished) && wait_seconds == 300),
        BackfillAction::LostActivation => activated && progress is Inactive,
        BackfillAction::Deferred => progress is Deferred,
        BackfillAction::Unavailable => progress is Unavailable,
    }
}
pub open spec fn provenance_prefix_at(previous: Seq<u8>, next: Seq<u8>, cut: int) -> bool {
    &&& 0 <= cut <= previous.len()
    &&& cut <= next.len()
    &&& forall|i: int| 0 <= i < cut ==> #[trigger] previous[i] == next[i]
    &&& (cut == previous.len() || cut == next.len() || previous[cut] != next[cut])
}
pub open spec fn provenance_cursor_prefix_rule(previous: &[u8], next: &[u8], result: usize) -> bool {
    provenance_prefix_at(previous@, next@, result as int)
}
pub open spec fn provenance_cursor_order_rule(previous: &[u8], next: &[u8], result: bool) -> bool {
    exists|cut: int| #[trigger] provenance_prefix_at(previous@, next@, cut)
        && result == ((cut < previous@.len() && cut < next@.len() && previous@[cut] < next@[cut])
            || (cut == previous@.len() && previous@.len() < next@.len()))
}
pub open spec fn provenance_page_rule(previous: Option<&[u8]>, next: Option<&[u8]>, last: Option<&[u8]>, result: CursorAction) -> bool {
    let advances = previous.is_none() || (next.is_some()
        && provenance_cursor_order_rule(previous.unwrap(), next.unwrap(), true));
    let can_advance = next.is_some() && last.is_some() && next.unwrap()@ =~= last.unwrap()@ && advances;
    match result {
        CursorAction::Advance => can_advance,
        CursorAction::Retry => next.is_some() && !can_advance,
        CursorAction::Restart => next.is_none(),
    }
}
pub open spec fn provenance_item_rule(outcome: Result<Option<bool>, ()>, result: Option<(u16, u16)>) -> bool {
    match result {
        None => outcome == Ok(None),
        Some((recorded, refused)) => match outcome {
            Ok(None) => false,
            Ok(Some(wrote)) => recorded == (if wrote { 1u16 } else { 0u16 }) && refused == 0,
            Err(()) => recorded == 0 && refused == 1,
        }
    }
}

pub open spec fn provenance_worker_timing_rule(timing: ProvenanceWorkerTiming) -> bool {
    timing.startup_delay_seconds == 30
        && timing.io_timeout_seconds == 15
        && timing.scan_delay_millis == 0
        && timing.item_delay_millis == 250
}

}
