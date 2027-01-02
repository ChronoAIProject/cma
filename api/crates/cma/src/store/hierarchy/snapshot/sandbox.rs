//! Configure the existing application read concerns and forward the caller session.
use super::{agent_projection::AgentReader, *};
use crate::store::agent_access_requests::Error as ApprovalError;
use crate::store::work_schema::credential_maintenance::read_renewal_notice;
use cma_core_store::snapshot_sandbox_read::rules::{renewal_notice_result, renewal_notice_target};
use cma_core_store::snapshot_sandbox_read::{self, SnapshotCollections};
use layer2_core::sandbox::Sandbox;
use std::future::Future;

pub(super) async fn read<R: AgentReader>(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Option<SandboxHierarchyRecord<R::Record>>, Error> {
    let snapshot = store.sandbox_snapshot_reads;
    snapshot_sandbox_read::read::<R, _, Error>(
        SnapshotCollections {
            sandboxes: &collection(&store.sandboxes, snapshot),
            workspaces: &collection(&store.workspaces, snapshot),
            worktrees: &collection(&store.worktrees, snapshot),
            agents: &collection(&store.agents, snapshot),
            snapshot,
            batched: store.sandbox_batched_reads,
        },
        id,
        session,
        read_sandbox,
        read_workspace,
        (store, read_notice),
    )
    .await
}

// formal: no decision — Supply the approval reader on the existing snapshot session.
fn read_notice<'a>(
    store: &'a MongoSandboxStore,
    document: &'a Document,
    sandbox: &'a Sandbox,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(bool, Option<AgentId>), Error>> {
    Box::pin(read_notice_with(document, sandbox, move |sandbox| {
        store.renewal_approval_agent(sandbox, session)
    }))
}

/// Read the renewal notice of this row, and only for a visible notice the Agent that asks for it.
// formal: blocked — Read approval only for a visible renewal notice using its Sandbox and session. | MongoDB driver and BSON | Core Store decision: snapshot_sandbox_read::rules::renewal_notice_target. The notice decoder can refuse first. The approval read preserves the driver error or reports corruption. Also decided by snapshot_sandbox_read::rules::renewal_notice_result. | store::hierarchy::snapshot::sandbox::tests::only_a_visible_notice_reads_its_own_approval
async fn read_notice_with<'a, Read>(
    document: &Document,
    sandbox: &'a Sandbox,
    approval: impl FnOnce(&'a Sandbox) -> Read,
) -> Result<(bool, Option<AgentId>), Error>
where
    Read: Future<Output = Result<Option<AgentId>, ApprovalError>>,
{
    let visible = read_renewal_notice(document, sandbox)?;
    let read = match renewal_notice_target(visible, sandbox) {
        None => None,
        Some(sandbox) => Some(approval(sandbox).await.map_err(|error| match error {
            ApprovalError::Driver(error) => Error::Driver(error),
            _ => Error::Domain(SandboxStoreError::Corrupt(
                "invalid service approval".into(),
            )),
        })),
    };
    renewal_notice_result(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::agent_access::AgentAccessError;
    use mongodb::bson::doc;
    use std::future::{ready, Ready};

    #[tokio::test]
    async fn only_a_visible_notice_reads_its_own_approval() {
        let sandbox = active_sandbox("sbx-renewal-approval");
        let visible = doc! {"credential_renewal": {
            "key_generation": i64::try_from(sandbox.credential.key_generation).unwrap(),
            "scope_floor": i64::try_from(sandbox.credential.service_access_generation_floor()).unwrap(),
            "failures": 1_i64,
            "notice": true,
            "retry_at_ms": 0_i64,
        }};
        let mut hidden = visible.clone();
        hidden
            .get_document_mut("credential_renewal")
            .unwrap()
            .insert("notice", false);
        let mut stale = visible.clone();
        stale
            .get_document_mut("credential_renewal")
            .unwrap()
            .insert("key_generation", -1_i64);
        let skip = |_: &Sandbox| -> Ready<Result<Option<AgentId>, ApprovalError>> {
            panic!("an absent, hidden, stale or unreadable notice must leave approval unread")
        };
        for document in [doc! {}, hidden, stale] {
            assert_eq!(
                read_notice_with(&document, &sandbox, skip).await.unwrap(),
                (false, None)
            );
        }
        let malformed = doc! {"credential_renewal": "not a renewal hold"};
        assert!(matches!(
            read_notice_with(&malformed, &sandbox, skip).await,
            Err(Error::Domain(SandboxStoreError::Corrupt(_)))
        ));

        for expected in [Some(AgentId("agt-renewal-approval".into())), None] {
            let answer = read_notice_with(&visible, &sandbox, |observed| {
                assert!(std::ptr::eq(observed, &sandbox));
                ready(Ok(expected.clone()))
            })
            .await
            .unwrap();
            assert_eq!(answer, (true, expected));
        }
        let driver = mongodb::error::Error::custom("approval read failed");
        let detail = driver.to_string();
        let error = read_notice_with(&visible, &sandbox, |_| {
            ready(Err(ApprovalError::Driver(driver)))
        })
        .await;
        assert!(matches!(error, Err(Error::Driver(error)) if error.to_string() == detail));

        let error = read_notice_with(&visible, &sandbox, |_| {
            ready(Err(ApprovalError::Domain(AgentAccessError::Unavailable)))
        })
        .await;
        assert!(matches!(
            error,
            Err(Error::Domain(SandboxStoreError::Corrupt(detail))) if detail == "invalid service approval"
        ));
    }
}
