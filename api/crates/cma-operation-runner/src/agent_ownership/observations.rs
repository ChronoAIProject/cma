//! Captured remote epochs follow a Sandbox checkpoint into its committing transaction.
use super::{OwnershipToken, MAX_SANDBOX_LIFECYCLE_AGENTS};
use crate::ownership::{admits_transport_observation, transport_observation_result};
use cma_sandbox_domain::ownership::OwnershipError;
use cma_types::AgentId;
use std::{collections::BTreeMap, future::Future, sync::Mutex};

tokio::task_local! {
    static OBSERVED: Mutex<BTreeMap<AgentId, OwnershipToken>>;
}

// formal: blocked — Scope the operation to a new Tokio task-local observation map. | observations_are_scoped_and_cannot_mix_two_epochs_for_one_capture
pub async fn transport_observation_scope<F: Future>(operation: F) -> F::Output {
    OBSERVED.scope(Mutex::new(BTreeMap::new()), operation).await
}

// formal: blocked — Apply admits_transport_observation under the task-local map lock, then apply transport_observation_result to the actual optional scope result. | full_observation_scope_refuses_even_an_identical_repeat
pub fn observe_transport(token: OwnershipToken) -> Result<(), OwnershipError> {
    let observed = OBSERVED.try_with(|observed| {
        let mut observed = observed.lock().unwrap();
        let prior = observed.get(&token.agent_id).map(OwnershipToken::identity);
        if !admits_transport_observation(
            prior,
            token.identity(),
            observed.len(),
            MAX_SANDBOX_LIFECYCLE_AGENTS,
        ) {
            return Err(OwnershipError::Stale);
        }
        observed.insert(token.agent_id.clone(), token);
        Ok(())
    });
    transport_observation_result(observed.ok())
}

// formal: blocked — Read the captured token from the Tokio task-local map, if the scope exists. | observations_are_scoped_and_cannot_mix_two_epochs_for_one_capture
pub fn observed_transport(id: &AgentId) -> Option<OwnershipToken> {
    OBSERVED
        .try_with(|observed| observed.lock().unwrap().get(id).cloned())
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_domain::ownership::PROTOCOL_VERSION;
    #[tokio::test]
    async fn observations_are_scoped_and_cannot_mix_two_epochs_for_one_capture() {
        let token = OwnershipToken {
            agent_id: AgentId("fixture".into()),
            instance_id: "one".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        };
        assert_eq!(observe_transport(token.clone()), Ok(()));
        assert_eq!(observed_transport(&token.agent_id), None);
        transport_observation_scope(async {
            observe_transport(token.clone()).unwrap();
            assert_eq!(observed_transport(&token.agent_id), Some(token.clone()));
            let mut next = token.clone();
            next.epoch += 1;
            assert_eq!(observe_transport(next), Err(OwnershipError::Stale));
            assert_eq!(observed_transport(&token.agent_id), Some(token.clone()));
        })
        .await;
        assert_eq!(observed_transport(&token.agent_id), None);
    }

    #[tokio::test]
    async fn full_observation_scope_refuses_even_an_identical_repeat() {
        let token = |index: usize| OwnershipToken {
            agent_id: AgentId(format!("agent-{index}")),
            instance_id: "manager".into(),
            epoch: 1,
            protocol: PROTOCOL_VERSION,
        };
        transport_observation_scope(async {
            for index in 0..MAX_SANDBOX_LIFECYCLE_AGENTS {
                observe_transport(token(index)).unwrap();
            }
            let existing = token(0);
            assert_eq!(
                observe_transport(existing.clone()),
                Err(OwnershipError::Stale)
            );
            assert_eq!(observed_transport(&existing.agent_id), Some(existing));
            let extra = token(MAX_SANDBOX_LIFECYCLE_AGENTS);
            assert_eq!(observe_transport(extra.clone()), Err(OwnershipError::Stale));
            assert_eq!(observed_transport(&extra.agent_id), None);
        })
        .await;
    }
}
