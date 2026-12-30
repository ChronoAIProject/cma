//! Serialize provider send authorization and rollback on the exact Create row.
use std::{sync::Arc, time::Duration};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer3_adapter::create_allocation::{
    AllocationDispatchJournal, AllocationObject, AllocationPost, AllocationResource,
    AllocationRollbackJournal, AllocationSend, CreateAllocation, CreateAllocationRollback,
    RecordedAllocationPost,
};
use layer3_adapter::{agent_sandbox::NativePoolCleanup, AdapterError, Result};
use mongodb::bson::{self, doc, Document};
use mongodb::options::{Acknowledgment, ReadConcern, WriteConcern};
use serde::Deserialize;

use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};
use crate::store::sandbox_admission::atomic_create::{
    cold_allocation_dispatch, journaled_cold_allocation_dispatch,
};
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::MongoSandboxStore;

struct MongoAllocationDispatch {
    store: MongoSandboxStore,
    context: OperationContext,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedPost {
    post: AllocationPost,
    object: Option<AllocationObject>,
    claim_cleanup: Option<NativePoolCleanup>,
    #[serde(default)]
    refused: bool,
}

impl MongoSandboxStore {
    pub(crate) fn create_allocation_journal(
        &self,
        context: &OperationContext,
    ) -> Result<(CreateAllocation, Arc<dyn AllocationRollbackJournal>)> {
        let allocation = create_identity(context)?;
        Ok((
            allocation,
            Arc::new(MongoAllocationDispatch {
                store: self.clone(),
                context: context.clone(),
            }),
        ))
    }
}

impl MongoAllocationDispatch {
    fn authority(&self) -> Result<Document> {
        let marker = journaled_cold_allocation_dispatch(&self.context).map_err(|_| invalid())?;
        Ok(doc! {"$and": [
            sandbox_phase_filter(
                "provisioning",
                &self.context,
                self.context.lease.phase,
                true,
            ).map_err(|_| invalid())?,
            {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]}},
        ]})
    }

    /// A POST authorized before R1 may return after takeover. Persist its
    /// outcome against the original dispatch without granting new send authority.
    fn receipt_authority(&self) -> Result<Document> {
        let marker = journaled_cold_allocation_dispatch(&self.context).map_err(|_| invalid())?;
        Ok(doc! {
            "_id": self.context.sandbox_id.as_str(),
            "$and": [
                {"$expr": {"$eq": ["$status", "provisioning"]}},
                {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]}},
                {"$expr": {"$eq": ["$op_lease.op_id", {"$literal": &self.context.lease.op_id}]}},
            ],
        })
    }

    async fn read_resource(
        &self,
        kind: AllocationResource,
        expected_runtime: Option<&Option<layer3_adapter::RuntimeHandle>>,
    ) -> Result<Option<RecordedPost>> {
        let field = field(kind);
        let mut authority = self.authority()?;
        if let Some(expected_runtime) = expected_runtime {
            authority.insert(
                "$expr",
                doc! {"$eq": [
                    {"$ifNull": ["$record.runtime.runtime_id", null]},
                    {"$literal": expected_runtime.as_ref().map(|runtime| runtime.as_str())},
                ]},
            );
        }
        let Some(row) = self
            .store
            .sandboxes
            .find_one(authority)
            .projection(doc! {field: 1})
            .read_concern(ReadConcern::linearizable())
            .max_time(Duration::from_secs(2))
            .await
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let Some(posts) = row.get("op_create_provider_posts") else {
            return Ok(None);
        };
        let posts = posts.as_document().ok_or_else(invalid)?;
        let Some(record) = posts.get(resource(kind)) else {
            return Ok(None);
        };
        let record = record.as_document().ok_or_else(invalid)?;
        let record: RecordedPost =
            bson::deserialize_from_document(record.clone()).map_err(|_| invalid())?;
        if record.post.allocation != create_identity(&self.context)?
            || record.post.resource != kind
            || (record.refused && record.object.is_some())
        {
            return Err(invalid());
        }
        Ok(Some(record))
    }

    fn validate_post(&self, post: &AllocationPost) -> Result<()> {
        if post.allocation != create_identity(&self.context)? {
            return Err(invalid());
        }
        post.scope.validate().map_err(Into::into)
    }

    async fn read(&self, post: &AllocationPost) -> Result<Option<RecordedPost>> {
        let recorded = self.read_resource(post.resource, None).await?;
        if recorded.as_ref().is_some_and(|record| record.post != *post) {
            return Err(invalid());
        }
        Ok(recorded)
    }
}

#[async_trait::async_trait]
impl AllocationDispatchJournal for MongoAllocationDispatch {
    async fn begin_post(&self, post: &AllocationPost) -> Result<AllocationSend> {
        if self.context.lease.phase != OpExecPhase::Executing {
            return Ok(AllocationSend::Closed);
        }
        let field = field(post.resource);
        self.validate_post(post)?;
        let mut authority = self.authority()?;
        authority.insert(&field, doc! {"$exists": false});
        authority.insert(
            "$expr",
            doc! {
                "$and": [
                    {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                    {"$in": [{"$type": "$op_create_provider_posts"}, ["missing", "object"]]},
                ],
            },
        );
        // Custody loss cancels the provider future. Leave the one send right
        // untouched when renewal is already due and there is less than a tick.
        let tick = ActiveOpLease::RENEWAL_INTERVAL.as_millis() as i64;
        let ready = doc! {"$lt": [
            {"$add": [{"$toLong": "$$NOW"}, tick]},
            {"$min": ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"]},
        ]};
        let entry = doc! {resource(post.resource): {
            "post": bson::serialize_to_document(post).map_err(|_| invalid())?,
        }};
        let staged = self
            .store
            .sandboxes
            .update_one(
                authority,
                vec![doc! {"$set": {
                    "op_create_provider_posts": {"$cond": [
                        ready,
                        {"$mergeObjects": ["$op_create_provider_posts", {"$literal": entry}]},
                        "$op_create_provider_posts",
                    ]}
                }}],
            )
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        if staged.modified_count == 1 {
            return Ok(AllocationSend::Send);
        }
        if staged.matched_count == 1 {
            return Err(AdapterError::Unavailable(
                "Create dispatch requires a renewed lease".into(),
            ));
        }
        Ok(match self.read(post).await? {
            Some(record) if record.refused => AllocationSend::Refused,
            Some(record) => AllocationSend::Observe(record.object),
            None => AllocationSend::Closed,
        })
    }

    async fn observe_post(&self, post: &AllocationPost, object: &AllocationObject) -> Result<()> {
        let field = field(post.resource);
        self.validate_post(post)?;
        let mut authority = self.receipt_authority()?;
        let post_field = format!("{field}.post");
        let object_field = format!("{field}.object");
        authority.insert(
            "$expr",
            doc! {"$eq": [format!("${post_field}"), {"$literal":
                bson::serialize_to_document(post).map_err(|_| invalid())?,
            }]},
        );
        authority.insert(format!("{field}.refused"), doc! {"$exists": false});
        authority.insert(&object_field, doc! {"$exists": false});
        let write = self
            .store
            .sandboxes
            .update_one(
                authority,
                doc! {"$set": {object_field:
                    bson::serialize_to_document(object).map_err(|_| invalid())?,
                }},
            )
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        if write.modified_count == 1
            || self
                .read(post)
                .await?
                .and_then(|record| record.object)
                .is_some_and(|recorded| recorded.uid == object.uid)
        {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    async fn refuse_post(&self, post: &AllocationPost) -> Result<()> {
        self.validate_post(post)?;
        let field = field(post.resource);
        let mut authority = self.receipt_authority()?;
        authority.insert(
            "$expr",
            doc! {"$eq": [
                format!("${field}.post"), {"$literal":
                    bson::serialize_to_document(post).map_err(|_| invalid())?,
                },
            ]},
        );
        authority.insert(format!("{field}.object"), doc! {"$exists": false});
        let refusal = format!("{field}.refused");
        authority.insert(&refusal, doc! {"$exists": false});
        let write = self
            .store
            .sandboxes
            .update_one(authority, doc! {"$set": {refusal: true}})
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        if write.modified_count == 1 || self.read(post).await?.is_some_and(|row| row.refused) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

#[async_trait::async_trait]
impl AllocationRollbackJournal for MongoAllocationDispatch {
    async fn fenced_post(
        &self,
        rollback: &CreateAllocationRollback,
        resource: AllocationResource,
    ) -> Result<Option<RecordedAllocationPost>> {
        if self.context.lease.phase != OpExecPhase::FencingRollback
            || rollback.allocation != create_identity(&self.context)?
            || rollback.owner_member != self.context.lease.owner_member
            || rollback.owner_epoch != self.context.owner_epoch
            || rollback.write_fence != self.context.lease.op_fence
            || rollback.action_key != self.context.quiescence_key().as_str()
        {
            return Ok(None);
        }
        Ok(self
            .read_resource(resource, Some(&rollback.original_runtime))
            .await?
            .map(|record| RecordedAllocationPost {
                post: record.post,
                object: record.object,
                claim_cleanup: record.claim_cleanup,
                refused: record.refused,
            }))
    }
    async fn checkpoint_claim_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        post: &RecordedAllocationPost,
        cleanup: &NativePoolCleanup,
    ) -> Result<bool> {
        cleanup.validate()?;
        if self
            .fenced_post(rollback, AllocationResource::Claim)
            .await?
            .as_ref()
            != Some(post)
        {
            return Ok(false);
        }
        let Some(object) = &post.object else {
            return Err(invalid());
        };
        if cleanup
            .claim
            .as_ref()
            .is_none_or(|claim| claim.uid != object.uid)
        {
            return Err(invalid());
        }
        let cleanup_field = "op_create_provider_posts.claim.claim_cleanup";
        let mut authority = self.authority()?;
        authority.insert(
            "$expr",
            doc! {"$and": [
                {"$eq": ["$op_create_provider_posts.claim.post", {"$literal":
                    bson::serialize_to_document(&post.post).map_err(|_| invalid())?,
                }]},
                {"$eq": ["$op_create_provider_posts.claim.object", {"$literal":
                    bson::serialize_to_document(object).map_err(|_| invalid())?,
                }]},
                {"$eq": [{"$ifNull": [format!("${cleanup_field}"), null]}, {"$literal":
                    bson::serialize_to_bson(&post.claim_cleanup).map_err(|_| invalid())?,
                }]},
            ]},
        );
        let result = self
            .store
            .sandboxes
            .update_one(
                authority,
                doc! {"$set": {cleanup_field:
                    bson::serialize_to_document(cleanup).map_err(|_| invalid())?,
                }},
            )
            .write_concern(majority())
            .await
            .map_err(unavailable)?;
        Ok(result.matched_count == 1)
    }
}

fn create_identity(context: &OperationContext) -> Result<CreateAllocation> {
    let QuiescenceTarget::Allocation { allocation_id, .. } = &context.quiescence_target else {
        return Err(invalid());
    };
    cold_allocation_dispatch(context).map_err(|_| invalid())?;
    Ok(CreateAllocation {
        sandbox_id: context.sandbox_id.to_string(),
        allocation_id: allocation_id.clone(),
        operation_id: context.lease.op_id.clone(),
        originating_fence: context.lease.originating_fence(),
        runtime_generation: context.runtime_generation,
    })
}

fn field(resource_kind: AllocationResource) -> String {
    format!("op_create_provider_posts.{}", resource(resource_kind))
}

fn resource(kind: AllocationResource) -> &'static str {
    match kind {
        AllocationResource::Sandbox => "sandbox",
        AllocationResource::Claim => "claim",
    }
}

fn invalid() -> AdapterError {
    AdapterError::Rejected("Create provider dispatch has no matching durable authority".into())
}

fn unavailable(_: mongodb::error::Error) -> AdapterError {
    AdapterError::Unavailable("Create provider dispatch authority is unavailable".into())
}

fn majority() -> WriteConcern {
    WriteConcern::builder().w(Acknowledgment::Majority).build()
}
