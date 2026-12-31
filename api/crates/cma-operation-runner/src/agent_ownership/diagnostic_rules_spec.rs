verus! {

pub open spec fn applied_outcome_result(applied: bool, outcome: &str) -> bool {
    outcome@ == if applied { "applied"@ } else { "rejected"@ }
}

pub open spec fn recorded_failure_result(diagnostics: Option<bool>, recorded: bool) -> bool {
    recorded <==> diagnostics == Some(true)
}

pub open spec fn recording_end_result(written: Result<(), OwnershipFailureReason>, event: NegotiationEvent) -> bool {
    event == match written {
        Ok(_) => NegotiationEvent::Recorded,
        Err(reason) => NegotiationEvent::Unconfirmed(reason),
    }
}

pub open spec fn settlement_outcome_result(settlement: Settlement, outcome: &str) -> bool {
    outcome@ == if settlement is Released { "released"@ } else { "superseded"@ }
}

pub open spec fn cleanup_names(cleanup: ReceiverCleanup) -> (Seq<char>, Seq<char>) {
    match cleanup {
        ReceiverCleanup::Acknowledged => ("acknowledged"@, "Receiver revocation acknowledged"@),
        ReceiverCleanup::StoppedAfterPause => ("stopped_after_pause"@, "Receiver stopped after committed Pause"@),
        ReceiverCleanup::StoppedBeforeRevive => ("stopped_before_revive"@, "Receiver from the boot replaced by committed Revive is absent"@),
        ReceiverCleanup::StoppedBeforeImageUpdate => ("stopped_before_image_update"@, "Receiver from the boot replaced by committed Image Update is absent"@),
        ReceiverCleanup::StoppedAfterRetirement => ("stopped_after_retirement"@, "Receiver stopped after committed Retirement"@),
        ReceiverCleanup::NoReceiver => (""@, ""@),
    }
}

pub open spec fn cleanup_record_result(cleanup: ReceiverCleanup, record: Option<(&'static str, &'static str)>) -> bool {
    &&& (record is None <==> cleanup is NoReceiver)
    &&& (record matches Some(record) ==> (record.0@, record.1@) == cleanup_names(cleanup))
}

pub open spec fn event_message(event: NegotiationEvent) -> Seq<char> {
    match event {
        NegotiationEvent::First(_) => "Receiver ownership negotiation failed"@,
        NegotiationEvent::Operation { .. } => "Receiver ownership operation failed"@,
        NegotiationEvent::Recorded => "Receiver ownership failure durably recorded"@,
        NegotiationEvent::Unconfirmed(_) => "Receiver ownership failure persistence unconfirmed"@,
    }
}

pub open spec fn event_record_result(event: NegotiationEvent, record: EventRecord) -> bool {
    &&& (record.warns <==> !(event is Recorded))
    &&& record.message@ == event_message(event)
    &&& (record.phase, record.stage, record.reason) == match event {
        NegotiationEvent::First(failure) => (Some(failure.phase), None::<&'static str>, Some(failure.reason)),
        NegotiationEvent::Operation { stage, reason } => (None::<OwnershipPhase>, Some(stage), Some(reason)),
        NegotiationEvent::Recorded => (None::<OwnershipPhase>, None::<&'static str>, None::<OwnershipFailureReason>),
        NegotiationEvent::Unconfirmed(reason) => (None::<OwnershipPhase>, None::<&'static str>, Some(reason)),
    }
    &&& (record.http_status, record.protocol, record.lease_ms) == match event {
        NegotiationEvent::First(failure) => (failure.http_status, failure.protocol, failure.lease_ms),
        _ => (None::<u16>, None::<u32>, None::<u64>),
    }
}

}
