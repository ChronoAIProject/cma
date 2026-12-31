use cma_codex_acp::{
    close_unsubscribe, completed_startup, persist_flush_budget, persist_request, persist_wait,
    process_factory, process_publication, process_read, process_start, queue_start,
    session_close_steps, session_list_cursor, session_list_entry, session_list_query, session_list_rows,
    InitPhase, ListCursor, PersistWait, ProcessFactory, ProcessRead,
    ProcessStart, SessionCloseStep,
};
use vstd::prelude::*;

verus! {

pub fn startup_precedence_preserves_the_observed_process() {
    let idle = queue_start::<u8>(&InitPhase::Idle);
    let ready = queue_start(&InitPhase::Ready(9u8));
    assert(idle == Some(InitPhase::Starting) && ready is None); // checks queue_start_rule as lifecycle-queue-start with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
    let cached = process_read(Some(9u8));
    let needs_watch = process_read::<u8>(None);
    assert(cached == ProcessRead::Cached(9u8) && needs_watch is WatchInitialization); // checks process_read_rule as lifecycle-read-process with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
    let active = completed_startup(InitPhase::Ready(13u8));
    let failed = completed_startup::<u8>(InitPhase::Failed);
    assert(active == Ok(13u8) && (failed matches Err(message) && message@ == "Bridge has not been initialized"@)); // checks completed_startup_rule as lifecycle-watch-read with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
    let earlier = process_start(Some(4u8));
    let missing = process_start::<u8>(None);
    assert(earlier == ProcessStart::Join(4u8) && missing is Start); // checks process_start_rule as lifecycle-launch-source with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
    let injected = process_factory(Some(8u8));
    let native = process_factory::<u8>(None);
    assert(injected == ProcessFactory::Injected(8u8) && native is Native); // checks process_factory_rule as lifecycle-factory with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
    let passed = process_publication::<u8, u8>(Ok(4u8));
    let refused = process_publication(Err::<u8, u8>(7u8));
    assert(passed is None && refused == Some(7u8)); // checks process_publication_rule as lifecycle-publication with lifecycle::startup_precedence_preserves_the_observed_process in tests::pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses
}

pub fn close_holds_its_fence_through_persist_and_unsubscribe() {
    let request = persist_request("thread-4");
    assert(request.session@ == "thread-4"@ && request.method@ == "thread/name/set"@ && request.placeholder@ == "New Agent"@); // checks persist_request_rule as lifecycle-persist-request with lifecycle::close_holds_its_fence_through_persist_and_unsubscribe in tests::repeat_initialize_and_session_lifecycle_match_wire_contract
    let waiting = persist_wait(Some(7u8));
    let skipping = persist_wait::<u8>(None);
    assert(waiting == PersistWait::Watch(7u8) && skipping is Skip); // checks persist_wait_rule as lifecycle-persist-wait with lifecycle::close_holds_its_fence_through_persist_and_unsubscribe in tests::repeat_initialize_and_session_lifecycle_match_wire_contract
    let budget = persist_flush_budget(1);
    let empty = persist_flush_budget(0);
    assert(budget == Some(2u64) && empty is None); // checks persist_flush_budget_rule as lifecycle-persist-budget with lifecycle::close_holds_its_fence_through_persist_and_unsubscribe in tests::repeat_initialize_and_session_lifecycle_match_wire_contract
    let steps = session_close_steps();
    assert(steps@[0] is Fence && steps@[1] is RetireOpen && steps@[2] is RemoveSession && steps@[3] is AwaitPersist && steps@[4] is RemovePlaceholder && steps@[5] is Unsubscribe && steps@[6] is ReleaseFence); // checks session_close_steps_rule as lifecycle-close-order with lifecycle::close_holds_its_fence_through_persist_and_unsubscribe in tests::repeat_initialize_and_session_lifecycle_match_wire_contract
    let available = close_unsubscribe(Ok::<u8, ()>(7), "thread-4");
    let unavailable = close_unsubscribe(Err::<u8, ()>(()), "thread-4");
    assert((available matches Some(request) && request.process == 7 && request.session@ == "thread-4"@ && request.method@ == "thread/unsubscribe"@) && unavailable is None); // checks close_unsubscribe_rule as lifecycle-unsubscribe with lifecycle::close_holds_its_fence_through_persist_and_unsubscribe in tests::repeat_initialize_and_session_lifecycle_match_wire_contract
}

pub fn list_retains_valid_session_identity_and_exact_projected_metadata() {
    let query = session_list_query(Some("forward"));
    let initial = session_list_query(None);
    assert(query.method@ == "thread/list"@ && (query.cursor matches Some(cursor) && cursor@ == "forward"@) && initial.cursor is None); // checks session_list_query_rule as lifecycle-list-query with lifecycle::list_retains_valid_session_identity_and_exact_projected_metadata in tests::lifecycle_list
    let rows: &[u8] = &[3, 1, 2];
    let observed = session_list_rows(Some(rows));
    let invalid = session_list_rows::<u8>(None);
    assert(observed@ == seq![3u8, 1u8, 2u8] && invalid@.len() == 0); // checks session_list_rows_rule as lifecycle-list-rows with lifecycle::list_retains_valid_session_identity_and_exact_projected_metadata in tests::lifecycle_list
    let cwd = 4u8;
    let name = 5u8;
    let preview = 6u8;
    let updated = 7u8;
    let accepted = session_list_entry(Some("thread-4"), Some(&cwd), Some(&name), Some(&preview), Some(&updated));
    let unnamed = session_list_entry(Some("thread-4"), None, None, Some(&preview), None);
    let invalid = session_list_entry(None, Some(&cwd), Some(&name), Some(&preview), Some(&updated));
    assert((accepted matches Some(entry) && entry.id@ == "thread-4"@ && entry.cwd == Some(&cwd) && entry.title == Some(&name) && entry.updated == Some(&updated)) && (unnamed matches Some(entry) && entry.title == Some(&preview)) && invalid is None); // checks session_list_entry_rule as lifecycle-list-entry with lifecycle::list_retains_valid_session_identity_and_exact_projected_metadata in tests::lifecycle_list
    let opaque_cursor = session_list_cursor(ListCursor::Present(19u8));
    let null = session_list_cursor::<u8>(ListCursor::Null);
    assert(opaque_cursor == Some(19u8) && null is None); // checks session_list_cursor_rule as lifecycle-list-cursor with lifecycle::list_retains_valid_session_identity_and_exact_projected_metadata in tests::lifecycle_list
}

}
