verus! {
    pub open spec fn stored_pair_rule(control: bool, message: bool, unused_key: bool, pair: StoredPair) -> bool {
        pair == if control && message {
            StoredPair::Repeat
        } else if !control && !message && unused_key {
            StoredPair::New
        } else {
            StoredPair::Conflict
        }
    }

    pub open spec fn pair_message_rule(existing: bool, reserved: bool, message: PairMessage) -> bool {
        message == if existing == reserved {
            PairMessage::Conflict
        } else if existing {
            PairMessage::Repeat
        } else {
            PairMessage::Reserved
        }
    }

    pub open spec fn pair_answer_rule(message: PairMessage, live: Option<bool>, answer: PairAnswer) -> bool {
        answer == if message is Repeat {
            PairAnswer::Return
        } else if message is Reserved && live is None {
            PairAnswer::AskClock
        } else if message is Reserved && live == Some(true) {
            PairAnswer::Return
        } else {
            PairAnswer::Conflict
        }
    }
}
