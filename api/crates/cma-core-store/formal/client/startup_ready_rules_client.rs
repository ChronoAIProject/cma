use cma_core_store::operation_rules::startup_ready_rules::*;
use vstd::prelude::*;

verus! {

pub fn publication() {
    let source = 8u32;
    let state = 19u16;
    let base = ReadyPublication {
        source: None, built: Some(Some(&state)), written: Some(ReadyWriteResult::Applied),
        signed_in: true, finished: Some(ReadyAnswer::Committed),
    };
    let first = startup_ready_publication_step(&base);
    let advanced = ReadyPublication { source: Some(Ok(&source)), ..base };
    let refused_source = startup_ready_publication_step(&ReadyPublication {
        source: Some(Err(ReadyAnswer::Replayed)), ..base
    });
    let build = startup_ready_publication_step(&ReadyPublication {
        built: None, ..advanced
    });
    let missing_state = startup_ready_publication_step(&ReadyPublication {
        built: Some(None), ..advanced
    });
    assert(refused_source == ReadyPublicationStep::ReturnSource(ReadyAnswer::Replayed));
    assert(build == ReadyPublicationStep::BuildState(&source)); // checks startup_ready_publication_rule with startup_ready_rules_client::publication in startup_ready_rules::ready_publication_writes_in_order_and_stops_at_the_first_refusal
    assert(missing_state == ReadyPublicationStep::End(ReadyAnswer::Superseded, false));
    let write = startup_ready_publication_step(&ReadyPublication {
        written: None, ..advanced
    });
    assert(write == ReadyPublicationStep::WriteReady(&state));
    let wrong_fence = startup_ready_publication_step(&ReadyPublication {
        source: Some(Ok(&source)), written: Some(ReadyWriteResult::StaleFence), ..base
    });
    assert(first == ReadyPublicationStep::ReadSource && wrong_fence == ReadyPublicationStep::End(ReadyAnswer::StaleFence, false));
    let applied = startup_ready_publication_step(&ReadyPublication {
        source: Some(Ok(&source)), signed_in: false, ..base
    });
    assert(applied == ReadyPublicationStep::EndSignIn(&state));
    let finish = startup_ready_publication_step(&ReadyPublication {
        finished: None, ..advanced
    });
    assert(finish == ReadyPublicationStep::Finish(&state));
    let done = startup_ready_publication_step(&ReadyPublication { source: Some(Ok(&source)), ..base });
    assert(done == ReadyPublicationStep::End(ReadyAnswer::Committed, true));
}

pub fn finish() {
    let command = 17u32;
    let event = 81u64;
    let facts = FinishStartup {
        worktree_advanced: true, event: Some(&event), first_command: Some(&command),
        command_released: false, lease_ended: Some(ReadyWriteResult::Applied),
    };
    let pending = startup_ready_finish_step(&facts);
    assert(pending == FinishStartupStep::ReleaseFirstCommand(&command)); // checks startup_ready_finish_rule with startup_ready_rules_client::finish in startup_ready_rules::ready_end_requires_the_event_and_original_command_before_lease_end
    let released = FinishStartup { command_released: true, lease_ended: None, ..facts };
    let lease = startup_ready_finish_step(&released);
    assert(lease == FinishStartupStep::EndLease(&event));
    let stale = startup_ready_finish_step(&FinishStartup {
        lease_ended: Some(ReadyWriteResult::StaleFence), ..released
    });
    assert(stale == FinishStartupStep::Superseded);
}

pub fn positions(head: u64) {
    let result = startup_ready_log_positions(head);
    let penultimate = u64::MAX - 1;
    let exact = startup_ready_log_positions(u64::MAX - 2);
    let overflow = startup_ready_log_positions(u64::MAX - 1);
    assert(exact == Some(ReadyLogPositions { conversation_opened: penultimate, status_changed: u64::MAX })); // checks startup_ready_log_positions_rule with startup_ready_rules_client::positions in startup_ready_rules::ready_has_two_consecutive_log_positions_or_refuses
    assert(overflow is None);
    assert(result matches Some(positions) ==> positions.conversation_opened as int > head as int && positions.status_changed as int == head as int + 2);
}

}
