use super::super::billing_authority::{self, usage_writer::Writer};
use super::super::sandbox_events::TransactionEventError;
use super::{
    records::{encode, number, Captured},
    *,
};
use layer2_core::{
    sandbox::SandboxStatus,
    sandbox_usage::{SandboxUsage, UsageEvent, UsageEventKind},
};
use mongodb::ClientSession;

impl CaptureStore {
    pub(in crate::store) async fn record(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
        sandbox: &layer2_core::sandbox::Sandbox,
        prior_status: Option<SandboxStatus>,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        layer2_core::sandbox_usage_evidence::project(event, event.started_at)
            .map_err(|_| Domain(corrupt()))?;
        // Re-read inside the lifecycle transaction so already-running compatible
        // replicas can switch on the same durable floor.
        let rows = billing_authority::read_rows(&self.database, session)
            .await
            .map_err(Driver)?;
        let writer = billing_authority::decode(rows).map_err(|_| Domain(corrupt()))?;
        let identity =
            doc! {"namespace":&self.config.namespace,"owner_issuer":&self.config.owner_issuer};
        let parent = self
            .collection("sandboxes")
            .update_one(
                doc! {
                    "_id":event.sandbox_id.as_str(), "owner":event.owner.as_str(),
                    "$or":[{"usage_capture_identity_v1":{"$exists":false}},
                        {"usage_capture_identity_v1":&identity}],
                },
                doc! {"$inc":{"usage_capture_fence_v1":1_i64},
                "$set":{"usage_capture_identity_v1":identity}},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if parent.matched_count != 1 {
            return Err(Domain(corrupt()));
        }
        let (mut stream, fresh) = self.stream(session, state, event).await?;
        let capture = Captured {
            stream_id: stream.id.clone(),
            source: event.clone(),
            previous_revision: (!fresh).then_some(stream.last_revision),
            source_gap: !fresh
                && (stream.last_revision.checked_add(1) != Some(event.revision)
                    || stream.last_ended_at != event.started_at
                    || event.kind == UsageEventKind::Baseline),
            tracking_started_at: state.tracking_started_at,
            complete_lifecycle: state.complete_lifecycle,
            resource: stream.resource.clone(),
        };
        let version = if matches!(writer, Writer::V2 { .. })
            && !capture.source_gap
            && (prior_status.is_some() && !fresh || event.started_at == event.ended_at)
        {
            records_v2::Version::V2(prior_status)
        } else {
            records_v2::Version::V1
        };
        let digest = version.digest(&capture).map_err(Domain)?;
        let mut row = doc! {
            "_id":event.transaction_id(), "document_schema_version":version.number(),
            "stream_id":&stream.id, "sandbox_id":event.sandbox_id.as_str(),
            "owner":event.owner.as_str(), "revision":number(event.revision).map_err(Domain)?,
            "source_digest":digest, "record":encode(&capture).map_err(Domain)?,
            "next_second":number(event.started_at).map_err(Domain)?, "complete":false,
        };
        version.write_prior(&mut row);
        self.collection(CAPTURES)
            .insert_one(row)
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        stream.last_revision = event.revision;
        stream.last_ended_at = event.ended_at;
        if sandbox.status == SandboxStatus::Retired
            && event.kind == UsageEventKind::ResourcesChanged
        {
            // A split retirement uses the final Sandbox for every interval.
            // Carry forward the recorded binding for each allocation still open.
            if !event.next_allocation.running {
                stream.resource.runtime_id = None;
                stream.resource.runtime_generation = None;
            }
            if event.next_allocation.disk_gib == 0 {
                stream.resource.home_id = None;
                stream.resource.home_generation = None;
            }
        } else {
            stream.resource = records::ResourceSnapshot::from_sandbox(sandbox);
        }
        let document = stream.document().map_err(Domain)?;
        if fresh {
            self.collection(STREAMS)
                .insert_one(document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            let updated = self
                .collection(STREAMS)
                .replace_one(doc! {"_id":&stream.id}, document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            if updated.matched_count != 1 {
                return Err(Domain(corrupt()));
            }
        }
        self.fence_completeness_source(session, &stream).await?;
        Ok(())
    }
}
