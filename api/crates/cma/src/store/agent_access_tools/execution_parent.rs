//! Parent Sandbox resolution helpers for access-tool write coordination.
use layer2_core::SandboxId;
use tokio::time::{timeout_at, Instant};

use super::execution::{bounded_retry_sleep, remaining_until};
use super::*;

impl MongoAgentAccessToolSource {
    pub(super) async fn resolve_parent_sandbox(
        &self,
        operation: &Operation<'_>,
        agent: Option<&AgentId>,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        match operation {
            Operation::Setup(_) => return Ok(None),
            Operation::Resolve(_, _, _, Some(numbered))
            | Operation::Confirm(_, _, Some(numbered)) => {
                if let Some(id) = numbered.sandbox_id() {
                    return Ok(Some(id));
                }
            }
            Operation::Authenticate(capability) => {
                return self.lookup_capability_sandbox(capability, deadline).await;
            }
            _ => {}
        }
        let Some(agent_id) = agent else {
            return Ok(None);
        };
        self.lookup_agent_sandbox(agent_id, deadline).await
    }

    async fn lookup_agent_sandbox(
        &self,
        agent_id: &AgentId,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut attempt = 0;
        loop {
            if attempt > 0 {
                let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline)
                else {
                    return Err(unavailable(()));
                };
                tokio::time::sleep(delay).await;
            }
            let Some(remaining) = remaining_until(deadline) else {
                return Err(unavailable(()));
            };
            match timeout_at(
                deadline,
                self.store
                    .agents
                    .find_one(doc! {"_id": agent_id.as_str()})
                    .projection(doc! {"sandbox_id": 1})
                    .max_time(remaining),
            )
            .await
            {
                Ok(Ok(Some(document))) => {
                    return Ok(document
                        .get_str("sandbox_id")
                        .ok()
                        .filter(|id| !id.is_empty())
                        .map(|id| SandboxId(id.to_owned())));
                }
                Ok(Ok(None)) => return Ok(None),
                Ok(Err(error)) if is_transient(&error) => {
                    attempt += 1;
                }
                Ok(Err(_)) | Err(_) => return Err(unavailable(())),
            }
        }
    }

    async fn lookup_capability_sandbox(
        &self,
        capability: &str,
        deadline: Instant,
    ) -> layer3_adapter::Result<Option<SandboxId>> {
        let id = records::hash(capability);
        let jitter = uuid::Uuid::new_v4().as_u128() as u64;
        let mut attempt = 0;
        loop {
            if attempt > 0 {
                let Some(delay) = bounded_retry_sleep(attempt, jitter, Instant::now(), deadline)
                else {
                    return Err(unavailable(()));
                };
                tokio::time::sleep(delay).await;
            }
            let Some(remaining) = remaining_until(deadline) else {
                return Err(unavailable(()));
            };
            match timeout_at(
                deadline,
                self.store
                    .agent_access_tools
                    .find_one(doc! {"_id": &id})
                    .projection(doc! {"record.scope.creation.sandbox_id": 1})
                    .max_time(remaining),
            )
            .await
            {
                Ok(Ok(Some(document))) => {
                    return Ok(document
                        .get_document("record")
                        .ok()
                        .and_then(|record| record.get_document("scope").ok())
                        .and_then(|scope| scope.get_document("creation").ok())
                        .and_then(|creation| creation.get_str("sandbox_id").ok())
                        .filter(|id| !id.is_empty())
                        .map(|id| SandboxId(id.to_owned())));
                }
                Ok(Ok(None)) => return Ok(None),
                Ok(Err(error)) if is_transient(&error) => {
                    attempt += 1;
                }
                Ok(Err(_)) | Err(_) => return Err(unavailable(())),
            }
        }
    }
}
