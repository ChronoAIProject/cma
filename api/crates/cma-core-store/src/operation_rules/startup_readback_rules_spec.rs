verus! {

pub open spec fn startup_ready_reconcile_rule<Row>(
    fence: Option<ReadyReadFence>, row: Option<Option<&Row>>, step: ReadyReconcileStep<'_, Row>,
) -> bool {
    let current = fence == Some(ReadyReadFence::Current);
    &&& (step is CheckFence <==> fence is None)
    &&& (step is StaleFence <==> fence == Some(ReadyReadFence::Stale))
    &&& (step is Superseded <==> fence == Some(ReadyReadFence::Superseded))
    &&& (step is ReadRow <==> current && row is None)
    &&& (step is Unresolved <==> current && row == Some(None))
    &&& (step matches ReadyReconcileStep::ReadReceipt(value) ==> current && row == Some(Some(value)))
}

pub open spec fn startup_ready_log_head_rule(
    claim: u64, recorded_claim: ReadyLogHead, source: ReadyLogHead, head: Option<u64>,
) -> bool {
    match (recorded_claim, source) {
        (ReadyLogHead::Missing, ReadyLogHead::Missing) => head == Some(claim),
        (ReadyLogHead::Recorded(prior), ReadyLogHead::Recorded(fresh)) =>
            if prior as int == claim as int && fresh >= prior {
                head == Some(fresh as u64)
            } else {
                head is None
            },
        _ => head is None,
    }
}

pub open spec fn confirms(value: Option<bool>) -> bool {
    value matches Some(accepted) && accepted
}

pub open spec fn startup_ready_readback_rule<Command>(
    facts: &ReadyReadback<'_, Command>, step: ReadyReadbackStep<'_, Command>,
) -> bool {
    let exact_claim = facts.receipt matches Some(ReadyReceiptRead::ExactClaim);
    let parents_stand = exact_claim && confirms(facts.parents);
    let publication_stands = parents_stand && confirms(facts.publication);
    let tree_stands = publication_stands && confirms(facts.worktree);
    let command_stands = tree_stands && confirms(facts.first_command);
    let release_stands = command_stands && (facts.expected_command is None || confirms(facts.release));
    let event_stands = release_stands && confirms(facts.event);
    let log_authorized = event_stands && confirms(facts.log_authority);
    let legacy = log_authorized && facts.segmented_log == Some(ReadyLogRead::Legacy);
    let legacy_first = legacy && confirms(facts.legacy_first);
    &&& (step is ReadReceipt <==> facts.receipt is None)
    &&& (step is Superseded <==> facts.receipt == Some(ReadyReceiptRead::ForeignClaim))
    &&& (step is ReadParents <==> exact_claim && facts.parents is None)
    &&& (step is ReadPublication <==> parents_stand && facts.publication is None)
    &&& (step is ReadWorktree <==> publication_stands && facts.worktree is None)
    &&& (step is ReadFirstCommand <==> tree_stands && facts.first_command is None)
    &&& (step is CheckRelease <==> command_stands && facts.expected_command is Some && facts.release is None)
    &&& (step matches ReadyReadbackStep::CheckRelease(command) ==> facts.expected_command == Some(command))
    &&& (step is ReadEvent <==> release_stands && facts.event is None)
    &&& (step is PrepareLogRead <==> event_stands && facts.log_authority is None)
    &&& (step is ReadSegmentedLog <==> log_authorized && facts.segmented_log is None)
    &&& (step is ReadLegacyFirst <==> legacy && facts.legacy_first is None)
    &&& (step is ReadLegacySecond <==> legacy_first && facts.legacy_second is None)
    &&& (step is Replayed <==> (log_authorized && facts.segmented_log == Some(ReadyLogRead::Exact))
        || (legacy_first && confirms(facts.legacy_second)))
}

}
