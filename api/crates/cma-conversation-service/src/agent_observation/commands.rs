//! Current command records are batched only while requests are pending. Results
//! are immutable receipt/state observations, never cached permission decisions.
use super::*;
use crate::observation_batch_rules::observation_batch;
use crate::observation_command_rules::{
    observation_command_batch, observation_command_reply, response_read_id, ObservationCommandBatch,
    ObservationCommandReply,
};
use layer2_core::ids::AgentResponseId;

pub(super) struct Request {
    pub id: AgentResponseId,
    pub reply: oneshot::Sender<Result<Arc<ObservedCommand>, AgentReadError>>,
}
impl AgentObservationService {
    // formal: core — Check the whole response ID, then forward the command result through the original deadline. | observation_command_rules::response_read_id
    pub(super) async fn command(
        &self,
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
    ) -> Result<Arc<ObservedCommand>, AgentReadError> {
        if !response_read_id(id.as_str().as_bytes()) {
            return Err(AgentReadError::NotFound);
        }
        let (reply, receive) = oneshot::channel();
        self.commands
            .try_send(Request {
                id: id.clone(),
                reply,
            })
            .map_err(|_| unavailable())?;
        authorization
            .bounded(async { receive.await.map_err(|_| unavailable())? })
            .await
    }
}
// formal: core — Fill one capped batch, require the full Store reply and send the exact selected result to each original request. | observation_command_rules::observation_command_batch, observation_batch_rules::observation_batch, observation_command_rules::observation_command_reply
pub(super) async fn run(
    service: Weak<AgentObservationService>,
    mut receive: mpsc::Receiver<Request>,
) {
    while let Some(first) = receive.recv().await {
        tokio::task::yield_now().await;
        let mut cohort = vec![first];
        while matches!(
            observation_command_batch::<Request, mpsc::error::TryRecvError>(
                cohort.len(),
                MAX_OBSERVATION_COHORT,
                None,
            ),
            ObservationCommandBatch::Poll,
        ) {
            let ObservationCommandBatch::Append(request) = observation_command_batch(
                cohort.len(),
                MAX_OBSERVATION_COHORT,
                Some(receive.try_recv()),
            ) else {
                break;
            };
            cohort.push(request);
        }
        let Some(service) = service.upgrade() else {
            return;
        };
        let ids: std::collections::BTreeSet<_> =
            cohort.iter().map(|request| request.id.clone()).collect();
        let ids: Vec<_> = ids.into_iter().collect();
        let records =
            tokio::time::timeout(Duration::from_secs(10), service.store.commands(&ids)).await;
        let records = match observation_batch(ids.len(), records) {
            Ok(records) => ids
                .into_iter()
                .zip(records.into_iter().map(|record| record.map(Arc::new)))
                .collect::<BTreeMap<_, _>>(),
            _ => {
                for request in cohort {
                    let _ = request.reply.send(Err(unavailable()));
                }
                continue;
            }
        };
        for request in cohort {
            let result = match observation_command_reply(records.get(&request.id).cloned()) {
                ObservationCommandReply::Retained(result) => result,
                ObservationCommandReply::Missing => Err(unavailable()),
            };
            let _ = request.reply.send(result);
        }
    }
}
