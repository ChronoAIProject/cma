verus! {

pub open spec fn status_prefix_rule(line: Seq<u8>, prefix: Seq<u8>, matched: bool) -> bool {
    matched == (prefix.len() <= line.len()
        && forall |i: int| 0 <= i < prefix.len() ==> (#[trigger] prefix[i]) == line[i])
}

pub open spec fn status_field_at(status: Seq<u8>, prefix: Seq<u8>, start: int) -> bool {
    &&& 0 <= start < status.len()
    &&& start == 0 || status[start - 1] == 10
    &&& start + prefix.len() <= status.len()
    &&& status.subrange(start, start + prefix.len() as int) =~= prefix
}

pub open spec fn first_status_field_rule(status: Seq<u8>, prefix: Seq<u8>, start: Option<usize>) -> bool {
    match start {
        Some(offset) => status_field_at(status, prefix, offset as int)
            && forall |index: int| 0 <= index < offset ==> !#[trigger] status_field_at(status, prefix, index),
        None => forall |index: int| 0 <= index < status.len() ==> !#[trigger] status_field_at(status, prefix, index),
    }
}

pub open spec fn status_line_end_rule(bytes: Seq<u8>, end: usize) -> bool {
    &&& end <= bytes.len()
    &&& end == bytes.len() || bytes[end as int] == 10
    &&& forall |i: int| 0 <= i < end ==> #[trigger] bytes[i] != 10
}

pub open spec fn kib_suffix_rule(value: Seq<u8>, end: Option<usize>) -> bool {
    let last = value.len() - 1;
    if 1 <= last && value[last - 1] == b'k' && value[last] == b'B' {
        end.is_some() && end.unwrap() as int == last - 1
    } else {
        end.is_none()
    }
}

pub open spec fn decimal_start(bytes: Seq<u8>) -> int {
    if bytes.len() > 0 && bytes[0] == 43 { 1 } else { 0 }
}

pub open spec fn decimal_digit(byte: u8) -> nat {
    if 48 <= byte <= 57 { (byte - 48) as nat } else { 0 }
}

// Interpret the digits as a base-ten number in unbounded arithmetic.
pub open spec fn decimal_value(bytes: Seq<u8>, start: int, end: int) -> nat
    decreases end - start,
{
    if start >= end {
        0
    } else {
        10 * decimal_value(bytes, start, end - 1) + decimal_digit(bytes[end - 1])
    }
}

pub open spec fn decimal_rule(bytes: Seq<u8>, result: Option<usize>) -> bool {
    let start = decimal_start(bytes);
    let end = bytes.len() as int;
    let value = decimal_value(bytes, start, end);
    let digits = forall |i: int| start <= i < end ==> 48 <= #[trigger] bytes[i] <= 57;
    if start < end && digits && value <= usize::MAX {
        result is Some && result->Some_0 as nat == value
    } else {
        result is None
    }
}

pub open spec fn live_blocks_rule(live: usize, quiescent: bool) -> bool {
    quiescent == (live == 0)
}

pub open spec fn deadline_rule(elapsed_seconds: u64, in_time: bool) -> bool {
    in_time == (elapsed_seconds < 120)
}

pub open spec fn retained_growth_rule(baseline: usize, rss: usize, growth: usize) -> bool {
    growth as int == if rss >= baseline { rss as int - baseline as int } else { 0 }
}

pub open spec fn retention_limit_rule(retained: usize, accepted: bool) -> bool {
    accepted == (retained <= 24576)
}

pub open spec fn retention_refusal_rule(baseline: usize, rss: usize, refusal: Option<usize>) -> bool {
    let difference = rss as int - baseline as int;
    if difference > 24576 {
        refusal is Some && refusal->Some_0 as int == difference
    } else {
        refusal is None
    }
}

pub open spec fn block_dimensions_rule(
    round: usize,
    worker: usize,
    item: usize,
    dimensions: (usize, usize, bool),
) -> bool {
    let cycle = seq![31usize, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16351, 32735];
    dimensions.0 == cycle[(round as int + worker as int + item as int) % 11]
        && dimensions.1 == if item % 7 == 0 { 64usize } else { 8usize }
        && dimensions.2 == (item % 3 == 0)
}

pub open spec fn grown_size_rule(size: usize, grown: Option<usize>) -> bool {
    let expected = size as int + 7;
    if expected > usize::MAX {
        grown.is_none()
    } else {
        grown.is_some() && grown.unwrap() as int == expected
    }
}

pub open spec fn allocation_step_rule<T>(
    allocated: Option<T>,
    grow: bool,
    next: AllocationStep<T>,
) -> bool {
    match next {
        AllocationStep::Refuse => allocated.is_none(),
        AllocationStep::Keep(block) => allocated == Some(block) && !grow,
        AllocationStep::Resize(block) => allocated == Some(block) && grow,
    }
}

pub open spec fn checkpoint_rule(completed: usize, checkpoint: Checkpoint) -> bool {
    match checkpoint {
        Checkpoint::Baseline => completed == 256,
        Checkpoint::Retention => completed != 256 && completed % 512 == 0,
        Checkpoint::None => completed != 256 && completed % 512 != 0,
    }
}

pub open spec fn peak_retention_rule(peak: usize, growth: usize, retained: usize) -> bool {
    retained >= peak && retained >= growth && (retained == peak || retained == growth)
}

pub open spec fn completion_rule<E>(
    exercised: Result<usize, E>,
    worker_failed: bool,
    sampled: Result<usize, E>,
    result: Result<(usize, usize), CompletionError<E>>,
) -> bool {
    match result {
        Err(CompletionError::Reported(error)) => exercised == Err(error)
            || (exercised is Ok && !worker_failed && sampled == Err(error)),
        Err(CompletionError::WorkerPanicked) => exercised is Ok && worker_failed,
        Ok((baseline, rss)) => exercised == Ok(baseline) && !worker_failed && sampled == Ok(rss),
    }
}

}
