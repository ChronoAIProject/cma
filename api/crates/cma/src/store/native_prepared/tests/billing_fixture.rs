use super::*;
use crate::sandbox::native_retire::original_native_runtime_id;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::sandbox_admission::atomic_create::create_admission_context;
use crate::store::MongoSandboxCredentialStore;
use layer3_adapter::wire::v4::{
    PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
};
use std::sync::Arc;

pub(in crate::store) struct BillingAdoption {
    operation: OperationContext,
    custody: Arc<MongoSandboxCredentialStore>,
    pub parent: Sandbox,
    receipt: PreparedCreateReceipt,
}

impl BillingAdoption {
    pub(in crate::store) async fn claim(store: &MongoSandboxStore, owner: &str) -> Self {
        open_ready_fixture::install_admission_routing(store);
        let mut plan = plan();
        plan.home_policy.capacity_gib = 1;
        let mut profile = plan.warm.profile.content.clone();
        profile.memory_mib = 500;
        let mut workspace = plan.warm.workspaces[0].profile.content.clone();
        workspace.agent_profiles.clear();
        let plan = NativePreparedPlan::new(
            profile,
            workspace,
            plan.warm.workspaces[0].agents[0].content.clone(),
            vec![ServiceId::new("service-a")],
            plan.warm.runtime_version,
            plan.warm.execution,
            plan.home_policy,
        )
        .unwrap();
        store
            .reconcile_native_prepared_target(Some(&plan), 1, NOW)
            .await
            .unwrap();
        let mut record = publish_ready(store).await;
        let home = record.payload.home.as_ref().unwrap();
        record.payload.runtime.as_mut().unwrap().runtime_id =
            original_native_runtime_id(home).unwrap();
        let updated = store
            .native_prepared
            .update_one(
                doc! {"_id": record.payload.id.as_str()},
                doc! {"$set": {"record.payload.runtime.runtime_id": &record.payload.runtime.as_ref().unwrap().runtime_id}},
            )
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1);
        let mut input = lifecycle_input(&plan);
        input.capacity.as_mut().unwrap().memory_mib = 500;
        let request = admit_lifecycle_fixture(store, &plan, owner, "usage-continuity", input).await;
        let SandboxAdmissionResult::Created(claimed) = admit_at(store, request, NOW).await.unwrap()
        else {
            panic!("expected a fresh admission from the warm pool");
        };
        assert_eq!(claimed.id, record.payload.id);
        assert_eq!(claimed.runtime, record.payload.runtime);
        assert_eq!(claimed.lifecycle.home, record.payload.home);
        assert_eq!(claimed.status, SandboxStatus::Provisioning);
        let lease = claimed.operation_lease().unwrap();
        assert_eq!(
            lease.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::ClaimPreparedSandbox
        );
        let mut operation = create_admission_context(
            store,
            &claimed,
            true,
            Some(u64::try_from(ready_receiver_token(&record).get_i64("fence").unwrap()).unwrap()),
            mongodb::bson::DateTime::now(),
        )
        .unwrap();
        operation.lease = lease.clone();
        let parent = store
            .read_executing_create(&operation)
            .await
            .unwrap()
            .unwrap();
        let lineage = store
            .read_owned_prepared_create(&parent)
            .await
            .unwrap()
            .unwrap();
        let (custody, credential) = store
            .issue_prepared_billing_fixture_credential(&parent, &operation)
            .await;
        let workspace = &lineage.reserved.workspaces[0];
        let agent = &workspace.agents[0];
        let worktree = store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap();
        let resources = PrepareAgentResourcesResponse::new(
            operation.lease.op_fence,
            PrepareAgentResourcesReceipt {
                rt_op_id: operation
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .to_string(),
                resources: PreparedAgentResources {
                    agent_id: layer3_adapter::AgentSlot::new(agent.id.as_str()),
                    worktree_path: worktree.path,
                    branch: crate::sandbox::native_prepared::prepared_worktree_branch(
                        parent.id.as_str(),
                    ),
                    base_commit: worktree.base_commit,
                    home: format!("/home/cma/.cma/agents/{}/home", agent.id),
                },
                conversation_id: layer3_adapter::ConversationId::new(
                    agent.conversation_id.as_deref().unwrap(),
                ),
                output_stream_id: uuid::Uuid::new_v4(),
            },
        );
        let receipt = PreparedCreateReceipt {
            parent: parent.clone(),
            lineage,
            credential,
            resources,
        };
        Self {
            operation,
            custody,
            parent,
            receipt,
        }
    }

    pub(in crate::store) async fn publish(
        &self,
        store: &MongoSandboxStore,
        at: &str,
    ) -> Confirmed<()> {
        let receipt = PreparedCreateReceipt {
            parent: self.receipt.parent.clone(),
            lineage: self.receipt.lineage.clone(),
            credential: self.receipt.credential.clone(),
            resources: self.receipt.resources.clone(),
        };
        store
            .commit_prepared_create(&self.operation, &self.custody, receipt, at)
            .await
            .unwrap()
    }

    pub(in crate::store) async fn assert_ready(&self, store: &MongoSandboxStore) -> Sandbox {
        let active = store.get_sandbox(&self.parent.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(active.runtime, self.parent.runtime);
        assert_eq!(active.lifecycle.home, self.parent.lifecycle.home);
        let workspace = &self.receipt.lineage.reserved.workspaces[0];
        assert_eq!(
            store
                .get_workspace(&workspace.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            WorkspaceStatus::Ready
        );
        assert_eq!(
            store
                .get_agent(&workspace.agents[0].id)
                .await
                .unwrap()
                .unwrap()
                .status,
            AgentStatus::Ready
        );
        active
    }
}
