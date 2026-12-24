use super::{Census, Member, Request, Result, Row, INVALID, MAX_SOURCE};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    agents::read_agent, sandboxes::read_sandbox, workspaces::read_workspace,
    worktrees::read_worktree,
};
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    Client, ClientSession, Database,
};
use sha2::{Digest, Sha256};
use std::time::Duration;

mod to_cma_platform;
pub(in crate::store) use to_cma_platform::observe;

type Classification = (
    &'static str,
    Option<layer2_core::sandbox::ledger_census::LedgerCensusAssessment>,
);

#[cfg(test)]
#[test]
fn census_reads_live_delete_custody_without_reactivating_settled_operations() {
    use crate::store::{
        agent_failure_pacing::ownership::SETTLED_OPERATION, agents::agent_document,
        sandbox_maintenance::mongo_integration_tests::ready_agent,
        sandbox_mongo_integration_tests::sandbox,
    };
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        AgentStatus,
    };

    let parent = sandbox("census");
    let mut agent = ready_agent(&parent, "agt_census");
    agent.status = AgentStatus::Deleting;
    let mut document = agent_document(&agent).unwrap();
    assert!(read_agent(&document).unwrap().operation_lease().is_none());

    let lease = ActiveOpLease::successor(
        None,
        "census-delete".into(),
        MajorOpKind::DeleteAgent,
        "census-member".into(),
        100,
    )
    .unwrap();
    let stored = mongodb::bson::serialize_to_document(&lease).unwrap();
    let fence = stored.get_i64("op_fence").unwrap();
    document.insert("op_lease", stored.clone());
    assert_eq!(
        read_agent(&document).unwrap().operation_lease(),
        Some(&lease)
    );

    for (operation_id, settled_fence) in [
        ("another-operation", fence),
        (lease.op_id.as_str(), fence + 1),
    ] {
        document.insert(
            SETTLED_OPERATION,
            doc! {"operation_id": operation_id, "op_fence": settled_fence},
        );
        assert_eq!(
            read_agent(&document).unwrap().operation_lease(),
            Some(&lease)
        );
    }
    document.insert(
        SETTLED_OPERATION,
        doc! {"operation_id": &lease.op_id, "op_fence": fence},
    );
    let settled = read_agent(&document).unwrap();
    assert!(settled.operation_lease().is_none());
    assert_eq!(settled.operation_fence(), lease.op_fence);

    let mut malformed = stored;
    malformed.remove("op_id");
    document.insert("op_lease", malformed);
    assert!(read_agent(&document).is_err());
}

struct Reader<'a> {
    database: &'a Database,
    session: &'a mut ClientSession,
    used: &'a mut usize,
    hash: &'a mut Sha256,
}

impl Reader<'_> {
    async fn get(&mut self, collection: &str, id: &str) -> Result<Option<Document>> {
        let document = self
            .database
            .collection::<Document>(collection)
            .find_one(doc! {"_id":id})
            .hint(Hint::Name("_id_".into()))
            .max_time(Duration::from_secs(5))
            .session(&mut *self.session)
            .await
            .map_err(|_| INVALID)?;
        let bytes = match &document {
            Some(value) => mongodb::bson::serialize_to_vec(value).map_err(|_| INVALID)?,
            None => Vec::new(),
        };
        *self.used = self.used.checked_add(bytes.len()).ok_or(INVALID)?;
        if *self.used > MAX_SOURCE {
            return Err(INVALID);
        }
        for value in [collection.as_bytes(), id.as_bytes(), &bytes] {
            self.hash.update((value.len() as u64).to_be_bytes());
            self.hash.update(value);
        }
        Ok(document)
    }
}
