verus! {

pub open spec fn startup_ready_publication_rule<Source, State>(
    facts: &ReadyPublication<'_, Source, State>, step: ReadyPublicationStep<'_, Source, State>,
) -> bool {
    let read = facts.source matches Some(Ok(_));
    let built = read && facts.built matches Some(Some(_));
    let written = built && facts.written matches Some(ReadyWriteResult::Applied);
    let ended_sign_in = written && facts.signed_in;
    &&& (step is ReadSource <==> facts.source is None)
    &&& (step matches ReadyPublicationStep::ReturnSource(answer) ==> facts.source == Some(Err(answer)))
    &&& (step is ReturnSource <==> facts.source matches Some(Err(_)))
    &&& (step is BuildState <==> read && facts.built is None)
    &&& (step matches ReadyPublicationStep::BuildState(source) ==> facts.source == Some(Ok(source)))
    &&& (step is WriteReady <==> built && facts.written is None)
    &&& (step is EndSignIn <==> written && !facts.signed_in)
    &&& (step is Finish <==> ended_sign_in && facts.finished is None)
    &&& (step matches ReadyPublicationStep::WriteReady(state) ==> facts.built == Some(Some(state)))
    &&& (step matches ReadyPublicationStep::EndSignIn(state) ==> facts.built == Some(Some(state)))
    &&& (step matches ReadyPublicationStep::Finish(state) ==> facts.built == Some(Some(state)))
    &&& (step matches ReadyPublicationStep::End(answer, commit) ==>
        (read && facts.built == Some(None) && answer is Superseded && !commit)
        || (built && facts.written == Some(ReadyWriteResult::StaleFence) && answer is StaleFence && !commit)
        || (built && facts.written == Some(ReadyWriteResult::Superseded) && answer is Superseded && !commit)
        || (ended_sign_in && facts.finished == Some(answer) && commit == (answer is Committed)))
}

pub open spec fn startup_ready_finish_rule<Command, Event>(
    facts: &FinishStartup<'_, Command, Event>, step: FinishStartupStep<'_, Command, Event>,
) -> bool {
    let event_appended = facts.worktree_advanced && facts.event is Some;
    let command_done = event_appended && (facts.first_command is None || facts.command_released);
    &&& (step is AdvanceWorktree <==> !facts.worktree_advanced)
    &&& (step is AppendEvent <==> facts.worktree_advanced && facts.event is None)
    &&& (step is ReleaseFirstCommand <==> event_appended && facts.first_command is Some && !facts.command_released)
    &&& (step matches FinishStartupStep::ReleaseFirstCommand(command) ==> facts.first_command == Some(command))
    &&& (step is EndLease <==> command_done && facts.lease_ended is None)
    &&& (step matches FinishStartupStep::EndLease(event) ==> facts.event == Some(event))
    &&& (step is Committed <==> command_done && facts.lease_ended == Some(ReadyWriteResult::Applied))
    &&& (step is Superseded <==> command_done && (facts.lease_ended matches Some(outcome) && !(outcome is Applied)))
}

pub open spec fn startup_ready_log_positions_rule(head: u64, positions: Option<ReadyLogPositions>) -> bool {
    &&& (positions is None <==> head as int + 2 > u64::MAX as int)
    &&& (positions matches Some(logs) ==> logs.conversation_opened as int == head as int + 1
        && logs.status_changed as int == logs.conversation_opened as int + 1)
}

}
