//! Persist one allocation source in the application checkpoint's transaction.

use crate::{
    allocated_capture_rules::{
        capture_key_fields, capture_link, capture_parent_fields, capture_resources, capture_writes,
        CaptureParentFields, CaptureWrite,
    },
    allocated_payload::billing_id,
    allocated_project::{ProjectError, ProjectionTransaction, CAPTURES, STREAMS},
    allocated_project_rules::projection_matched,
    allocated_stream_records::{
        encode, hash, load_allocated_stream, number, AllocatedStreamStoreError, Captured,
        ResourceSnapshot,
    },
    sandbox_usage::{SandboxUsage, UsageEvent},
    sandbox_usage_evidence::project,
};
use cma_types::operation_keys::DeterministicKeyTree;
use mongodb::{bson::doc, error::Error as MongoError, ClientSession};

pub struct CaptureRequest<'a> {
    pub namespace: &'a str,
    pub owner_issuer: &'a str,
    pub state: &'a SandboxUsage,
    pub event: &'a UsageEvent,
}

#[async_trait::async_trait]
pub trait CaptureParent: Sync {
    async fn fence_parent(
        &self,
        session: &mut ClientSession,
        fields: &CaptureParentFields<'_>,
    ) -> Result<u64, MongoError>;
}

// formal: core — Use the original MongoDB session and actual parent and stream rows to apply the retained write plan. | allocated_capture_rules::capture_writes
pub async fn record<T: ProjectionTransaction + CaptureParent>(
    io: &T,
    session: &mut ClientSession,
    request: &CaptureRequest<'_>,
    next_resource: &(impl Fn() -> ResourceSnapshot + Sync),
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};

    let event = request.event;
    let state = request.state;
    project(event, event.started_at).map_err(|_| Corrupt)?;
    let fields = capture_parent_fields(
        event.sandbox_id.as_str(),
        event.owner.as_str(),
        request.namespace,
        request.owner_issuer,
    );
    if !projection_matched(io.fence_parent(session, &fields).await.map_err(Driver)?) {
        return Err(Corrupt);
    }
    let (mut stream, fresh) = load_allocated_stream(
        &io.collection(STREAMS),
        session,
        request.namespace,
        request.owner_issuer,
        state,
        event,
        || {
            let (sandbox, namespace, created) = capture_key_fields(
                event.sandbox_id.as_str(),
                request.namespace,
                state.created_at,
            );
            let identity = DeterministicKeyTree::new(sandbox, namespace, created);
            (
                billing_id(&identity, "allocated-stream", ""),
                billing_id(&identity, "allocated-source", ""),
            )
        },
    )
    .await
    .map_err(|error| match error {
        AllocatedStreamStoreError::Driver(error) => Driver(error),
        AllocatedStreamStoreError::Corrupt(_) => Corrupt,
    })?;
    let link = capture_link(
        fresh,
        stream.last_revision,
        stream.last_ended_at,
        event.revision,
        event.started_at,
        &event.kind,
    );
    let writes = capture_writes(fresh, event.revision, event.ended_at);
    let mut resources = capture_resources(stream.resource.clone(), next_resource());
    for write in writes.steps {
        match write {
            CaptureWrite::Source => {
                let capture = Captured {
                    stream_id: stream.id.clone(),
                    source: event.clone(),
                    previous_revision: link.previous,
                    source_gap: link.gap,
                    tracking_started_at: state.tracking_started_at,
                    complete_lifecycle: state.complete_lifecycle,
                    resource: std::mem::take(&mut resources.retained),
                };
                let bytes = serde_json::to_vec(&capture).map_err(|_| Corrupt)?;
                io.collection(CAPTURES)
                    .insert_one(doc! {
                        "_id":event.transaction_id(),"document_schema_version":1_i64,
                        "stream_id":&stream.id,"sandbox_id":event.sandbox_id.as_str(),
                        "owner":event.owner.as_str(),"revision":number(event.revision).map_err(|_| Corrupt)?,
                        "source_digest":hash(&bytes),"record":encode(&capture).map_err(|_| Corrupt)?,
                        "next_second":number(event.started_at).map_err(|_| Corrupt)?,"complete":false,
                    })
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                stream.last_revision = writes.revision;
                stream.last_ended_at = writes.ended;
                stream.resource = std::mem::take(&mut resources.successor);
            }
            CaptureWrite::StreamInsert => {
                io.collection(STREAMS)
                    .insert_one(stream.document().map_err(|_| Corrupt)?)
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
            }
            CaptureWrite::StreamReplace => {
                let updated = io
                    .collection(STREAMS)
                    .replace_one(
                        doc! {"_id":&stream.id},
                        stream.document().map_err(|_| Corrupt)?,
                    )
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                if !projection_matched(updated.matched_count) {
                    return Err(Corrupt);
                }
            }
            CaptureWrite::CompletenessFence => io.fence(session, &stream).await?,
        }
    }
    Ok(())
}
