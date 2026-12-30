verus! {

pub open spec fn prompt_route_rule(
    session_event: bool,
    has_turn_identity: bool,
    bound_matches: Option<bool>,
    awaiting_start: bool,
    overflowed: bool,
    result: PromptRoute,
) -> bool {
    let forward = session_event || (has_turn_identity && bound_matches == Some(true));
    let buffer = !session_event && has_turn_identity && bound_matches.is_none() && awaiting_start && !overflowed;
    (result == PromptRoute::Forward <==> forward)
        && (result == PromptRoute::Buffer <==> buffer)
        && (result == PromptRoute::Drop <==> !(forward || buffer))
}

pub open spec fn buffered_frame_rule(count: int, buffered: int, frame: int, result: bool) -> bool {
    result == (count < 128 && buffered + frame <= 1048576)
}

pub open spec fn turn_identity_rule(observed: (Option<&str>, Option<&str>), bound: (&str, &str), result: bool) -> bool {
    result == (observed.0.is_some() && observed.1.is_some()
        && (observed.0->Some_0@, observed.1->Some_0@) == (bound.0@, bound.1@))
}

impl PromptBufferBytes {
    #[verifier::type_invariant]
    spec fn bounded(self) -> bool {
        self.0 <= 1_048_576
    }
}

pub closed spec fn buffer_bytes(buffer: &PromptBufferBytes) -> usize {
    buffer.0
}

pub open spec fn empty_prompt_buffer_rule(buffer: &PromptBufferBytes) -> bool {
    buffer_bytes(buffer) == 0
}

pub open spec fn buffer_admission_rule(buffered: usize, count: usize, frame: usize, result: Option<PromptBufferBytes>) -> bool {
    let accepted = count < 128 && buffered as int + frame as int <= 1048576;
    result.is_some() == accepted && (accepted ==> buffer_bytes(&result->Some_0) as int == buffered as int + frame as int)
}

pub open spec fn observed_prompt_route_rule(
    method: &str, methods: Seq<&str>, thread: Option<&str>, turn: Option<&str>, bound: Option<(&str, &str)>,
    awaiting: bool, overflowed: bool, result: PromptRoute,
) -> bool {
    let known = exists |i: int| 0 <= i < methods.len() && (#[trigger] methods[i])@ == method@;
    let bound_matches = match bound {
        Some(binding) => Some(turn_identity_rule((thread, turn), binding, true)),
        None => None,
    };
    prompt_route_rule(
        turn is None && known,
        thread is Some && turn is Some,
        bound_matches, awaiting, overflowed, result,
    )
}

pub open spec fn prompt_frame_size_rule(params_bytes: Option<usize>, method_bytes: usize, result: usize) -> bool {
    &&& (params_bytes.is_none() ==> result == method_bytes)
    &&& (params_bytes.is_some() ==> result as int == method_bytes as int + params_bytes->Some_0 as int)
}

pub open spec fn prompt_push_rule<T>(pending: &BufferedPrompt<T>, frame_bytes: usize, frame: T, next: &BufferedPrompt<T>) -> bool {
    let total = buffer_bytes(&pending.bytes) as int + frame_bytes as int;
    let admit = pending.frames@.len() < 128 && total <= 1_048_576;
    if admit {
        &&& next.frames@ == pending.frames@.push(frame)
        &&& buffer_bytes(&next.bytes) as int == total
        &&& next.overflowed == pending.overflowed
    } else {
        &&& next.frames@.len() == 0
        &&& buffer_bytes(&next.bytes) == 0
        &&& next.overflowed
    }
}

}
