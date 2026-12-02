use layer3_adapter::{
    agent_sandbox::{NativePoolAuditMode, NativePoolAuditRequest},
    Result,
};
use mongodb::bson::{self, doc, DateTime, Document};

use super::{exact, invalid, unavailable, MongoNativePoolAdmission, DOCUMENT_SCHEMA_VERSION, KIND};

const VERSION: i64 = 1;

pub(super) struct Recording {
    pub(super) mode: NativePoolAuditMode,
    principal: String,
}

pub(super) fn dispatched(permit: &str) -> Document {
    doc! {
        "_id": permit, "kind": exact(KIND), "state": exact("dispatched"),
        "document_schema_version": exact(DOCUMENT_SCHEMA_VERSION),
    }
}

pub(super) fn ready_for_settlement() -> Document {
    doc! {"$or": [
        {"dispatch_audit": {"$exists": false}},
        {"dispatch_audit.version": exact(VERSION), "dispatch_audit.sealed": exact(true),
         "dispatch_audit.pending": {"$exists": false}},
        {"dispatch_audit.version": exact(VERSION), "dispatch_audit.sequence": exact(0_i64),
         "dispatch_audit.writer": {"$exists": false}, "dispatch_audit.pending": {"$exists": false}},
    ]}
}

impl MongoNativePoolAdmission {
    pub(crate) fn with_audit_recording(mut self, principal: Option<String>, marker: bool) -> Self {
        let mode = if marker {
            NativePoolAuditMode::Marker
        } else {
            NativePoolAuditMode::Audit
        };
        self.audit_recording = principal.map(|principal| Recording { mode, principal });
        self
    }

    pub(super) fn new_audit_history(&self) -> Result<Option<Document>> {
        let Some(recording) = self.audit_recording.as_ref() else {
            return Ok(None);
        };
        let scope = bson::serialize_to_bson(&self.scope).map_err(|_| invalid())?;
        Ok(Some(doc! {
            "version": VERSION, "scope": scope, "principal": &recording.principal, "sealed":false,
            "sequence": 0_i64, "requests": [],
        }))
    }

    pub(super) async fn record_audit_request(
        &self,
        permit: &str,
        writer: &str,
        request: &NativePoolAuditRequest,
    ) -> Result<()> {
        let recording = self.audit_recording.as_ref().ok_or_else(invalid)?;
        if request.marker.is_some() != (recording.mode == NativePoolAuditMode::Marker) {
            return Err(invalid());
        }
        let mut entry = bson::serialize_to_document(request).map_err(|_| invalid())?;
        entry.insert("writer", writer);
        entry.insert("recorded_at", DateTime::now());
        let pending =
            doc! {"writer":writer, "audit_id":&request.audit_id, "sequence":request.sequence};
        let mut filter = dispatched(permit);
        let previous = request
            .sequence
            .checked_sub(1)
            .filter(|sequence| *sequence >= 0)
            .ok_or_else(invalid)?;
        filter.extend(open_history(previous));
        filter.insert(
            "dispatch_audit.principal",
            exact(recording.principal.as_str()),
        );
        let scope = bson::serialize_to_bson(&self.scope).map_err(|_| invalid())?;
        filter.insert("dispatch_audit.scope", exact(scope));
        if previous == 0 {
            // Only a fresh permit issued with recording enabled can start a
            // history. A legacy permit cannot prove its earlier wire history.
            filter.insert("dispatch_audit.writer", doc! {"$exists":false});
        } else {
            filter.insert("dispatch_audit.writer", exact(writer));
        }
        self.update_audit(
            filter,
            doc! {
                "$set":{"dispatch_audit.sequence":request.sequence, "dispatch_audit.writer":writer,
                        "dispatch_audit.pending":pending},
                "$push":{"dispatch_audit.requests":entry},
            },
        )
        .await
    }

    pub(super) async fn finish_audit_send(
        &self,
        permit: &str,
        writer: &str,
        audit_id: &str,
        sequence: i64,
    ) -> Result<()> {
        let mut filter = dispatched(permit);
        // An already authorized send can return after the writer is fenced.
        filter.extend(doc! {
            "dispatch_audit.version":exact(VERSION), "dispatch_audit.sealed":exact(false),
            "dispatch_audit.pending": exact(doc! {"writer":writer, "audit_id":audit_id, "sequence":sequence}),
        });
        self.update_audit(filter, doc! {"$unset":{"dispatch_audit.pending":""}})
            .await
    }

    pub(super) async fn seal_audit_history(
        &self,
        permit: &str,
        writer: &str,
        sequence: i64,
    ) -> Result<()> {
        let mut filter = dispatched(permit);
        filter.extend(open_history(sequence));
        filter.insert("dispatch_audit.writer", exact(writer));
        self.update_audit(filter, doc! {"$set":{"dispatch_audit.sealed":true}})
            .await
    }

    async fn update_audit(&self, filter: Document, update: Document) -> Result<()> {
        let result = self
            .rows
            .update_one(filter, update)
            .await
            .map_err(|_| unavailable())?;
        if result.matched_count != 1 {
            return Err(invalid());
        }
        Ok(())
    }
}

fn open_history(sequence: i64) -> Document {
    doc! {
        "dispatch_audit.version":exact(VERSION),
        "dispatch_audit.sequence":exact(sequence), "dispatch_audit.sealed":exact(false),
        "dispatch_audit.pending":{"$exists":false},
    }
}
