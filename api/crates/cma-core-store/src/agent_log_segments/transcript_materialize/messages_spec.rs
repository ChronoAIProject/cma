verus! {

pub open spec fn transcript_message_action_rule<Text>(
    turn: u64, end: Option<u64>, position: u64, event: TranscriptEvent<Text>,
    result: MessageAction<Text>,
) -> bool {
    let within = turn <= position && match end {
        Some(last) => position <= last,
        None => true,
    };
    match result {
        MessageAction::Corrupt => !within || match event {
            TranscriptEvent::Start(start) => start != turn,
            _ => false,
        },
        MessageAction::Skip => within && (event is Other || event == TranscriptEvent::Start(turn)),
        MessageAction::Owner(text) => within && event == TranscriptEvent::Owner(text),
        MessageAction::Agent(text) => within && event == TranscriptEvent::Agent(text),
    }
}

pub open spec fn transcript_bytes_rule(
    used: usize, object: usize, has_messages: bool, mirror: Option<(usize, bool)>, result: Option<usize>,
) -> bool {
    let mirror_bytes = match mirror {
        None => 0int,
        Some((text, separator)) => text as int + (if separator { 1int } else { 0int }),
    };
    let total = used as int + object as int + mirror_bytes + (if has_messages { 1int } else { 0int });
    match result {
        Some(bytes) => bytes as int == total,
        None => total > usize::MAX as int,
    }
}

}
