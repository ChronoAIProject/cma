use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use super::*;

#[tokio::test]
async fn creation_refresh_never_retries_ambiguous_commit_or_other_refusals() {
    for prepared in [false, true] {
        for refusal in [
            None,
            Some(CommandLedgerError::Conflict),
            Some(CommandLedgerError::NotAdmissible),
            Some(CommandLedgerError::StaleClaim),
            Some(CommandLedgerError::QueueFull),
            Some(CommandLedgerError::Unavailable),
        ] {
            let (store, authority, _) = fixture(prepared).await;
            let lost_reply = refusal.is_none();
            let recorded = Arc::new(RecordedReservations {
                refusal: refusal.clone(),
                lost_reply,
                ..RecordedReservations::new(store.clone())
            });
            let service = AgentCommandService::new(
                recorded.clone(),
                Arc::new(ResourceAccessService::new(store.clone(), authority.clone())),
                authority.clone(),
            );
            let outcome = service
                .admit(
                    &context("owner"),
                    "selected-credential",
                    CommandSubmissionSource::Api,
                    submission("uncertain"),
                )
                .await;
            assert_eq!(recorded.requests.lock().unwrap().len(), 1);
            assert_eq!(authority.calls.load(Ordering::SeqCst), 1);
            let recovered = service
                .lookup_admitted(
                    &context("owner"),
                    "selected-credential",
                    CommandSubmissionSource::Api,
                    submission("uncertain"),
                )
                .await
                .unwrap();
            let commands = store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items;
            assert_eq!(commands.len(), usize::from(lost_reply));
            if lost_reply {
                let accepted =
                    outcome.expect("same-request receipt is visible after the lost reply");
                let original = recorded.requests.lock().unwrap()[0].clone();
                assert_eq!(
                    commands[0].receipt.envelope.command_id,
                    original.envelope.command_id
                );
                assert_eq!(commands[0].receipt.response_id, original.response_id);
                assert!(commands[0].work.dispatch.is_none());
                let recovered = recovered.expect("same key must recover the committed receipt");
                assert_eq!(accepted.receipt.command_id, original.envelope.command_id);
                assert_eq!(accepted.receipt.response_id, original.response_id);
                assert_eq!(recovered, accepted);
            } else {
                let CommandAdmissionError::Ledger(error) = outcome.unwrap_err() else {
                    panic!("expected ledger refusal");
                };
                assert_eq!(Some(error), refusal);
                assert_eq!(recovered, None);
            }
            assert_eq!(recorded.requests.lock().unwrap().len(), 1);
        }
    }
}
