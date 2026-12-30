verus! {

pub open spec fn worker_transition(
    from: AgentAccessPhase, to: AgentAccessPhase, allowed: bool,
) -> bool {
    allowed <==> match to {
        AgentAccessPhase::WaitingQuiet => from is Connecting,
        AgentAccessPhase::Granting => from is Pausing,
        AgentAccessPhase::Notifying => from is Updating || from is Reviving || from is Notifying,
        AgentAccessPhase::Succeeded => from is Notifying,
        _ => false,
    }
}

pub open spec fn claim_revision_is_next(previous: u64, revision: Option<u64>) -> bool {
    &&& (revision.is_none() <==> previous == u64::MAX)
    &&& (revision.is_some() ==> revision.unwrap() as int == previous as int + 1)
}

pub open spec fn one_replacement_matches(matched: u64, accepted: bool) -> bool {
    &&& (matched == 0 ==> !accepted)
    &&& (matched > 1 ==> !accepted)
    &&& (matched == 1 ==> accepted)
}

pub open spec fn worker_holder_fits(byte_length: usize, blank: bool, accepted: bool) -> bool {
    &&& (blank ==> !accepted)
    &&& (!blank ==> (accepted <==> byte_length <= 128))
}

pub open spec fn access_retry_millis_match(millis: u128, delay: Option<i64>) -> bool {
    &&& (delay.is_some() <==> millis <= 86_400_000)
    &&& (delay.is_some() ==> delay.unwrap() as int == millis)
}

pub open spec fn failure_code_byte(byte: u8) -> bool {
    byte == 95 || 97 <= byte <= 122
}

pub open spec fn worker_failure_code(code: Seq<u8>, accepted: bool) -> bool {
    accepted <==> {
        &&& 1 <= code.len() <= 96
        &&& forall |index: int| 0 <= index < code.len() ==> failure_code_byte(code[index])
    }
}

}
