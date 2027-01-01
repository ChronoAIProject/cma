verus! {

pub open spec fn event_batch_rule(count: usize, batch: EventBatch) -> bool {
    match batch {
        EventBatch::Empty => count == 0,
        EventBatch::One => count == 1,
        EventBatch::Many => count > 1,
    }
}

pub open spec fn event_sequence_rule(first: u64, offset: u64, sequence: Option<u64>) -> bool {
    match sequence {
        Some(sequence) => sequence as int == first as int + offset as int,
        None => first as int + offset as int > u64::MAX as int,
    }
}

pub open spec fn duplicate_write_rule(codes: Seq<i32>, taken: bool) -> bool {
    taken == (exists |index: int| 0 <= index < codes.len() && #[trigger] codes[index] == 11_000)
}

pub open spec fn grant_event_admitted_rule<S, K>(event: GrantEvent<S, K>, admitted: Result<S, GrantEvent<S, K>>) -> bool {
    match admitted {
        Ok(scope) => event == GrantEvent::<S, K>::AccessRevised(scope),
        Err(refused) => refused == event && event is Other,
    }
}

}
