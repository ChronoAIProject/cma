//! Serde and error rendering for the document domain types.

use super::document_artifacts::{DocumentListing, DocumentReceipt};
use super::rules::*;
use cma_conversation_types::sandbox::answer_deliverables::DeliverableResource;
use cma_types::{resource_access::ResourceOwner, AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde::{de::Deserializer, ser::Serializer, Deserialize, Serialize};
use std::fmt;

#[derive(Serialize, Deserialize)]
#[serde(remote = "AgentId", transparent)]
pub(crate) struct AgentIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "SandboxId", transparent)]
pub(crate) struct SandboxIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "WorkspaceId", transparent)]
pub(crate) struct WorkspaceIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "WorktreeId", transparent)]
pub(crate) struct WorktreeIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "SubjectId", transparent)]
pub(crate) struct SubjectIdWire(String);

#[derive(Serialize, Deserialize)]
#[serde(remote = "ResourceOwner", rename = "ResourceOwner")]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ResourceOwnerWire {
    Person {
        #[serde(with = "SubjectIdWire")]
        subject: SubjectId,
    },
    Organization {
        #[serde(with = "SubjectIdWire")]
        subject: SubjectId,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DeliverableResource", rename = "DeliverableResource")]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DeliverableResourceWire {
    AgentArtifact { id: String },
    Document { id: String, revision: u64 },
    LiveFile { path: String },
}

pub(crate) struct DeliverableResourceEncoding<'a>(pub(crate) &'a DeliverableResource);

impl Serialize for DeliverableResourceEncoding<'_> {
    // formal: no decision — Serialize the original resource with its matching wire declaration.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DeliverableResourceWire::serialize(self.0, serializer)
    }
}

impl fmt::Display for DocumentError {
    // formal: core — Render the selected message with fmt::Formatter. | rules::error_text
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(error_text(*self))
    }
}

impl std::error::Error for DocumentError {}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentPermission")]
#[serde(rename_all = "snake_case")]
enum DocumentPermissionWire {
    Read,
    Comment,
}

impl Serialize for DocumentPermission {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentPermissionWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentPermission {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentPermissionWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentAccess")]
#[serde(rename_all = "snake_case")]
enum DocumentAccessWire {
    Owner,
    Read,
    Comment,
}

impl Serialize for DocumentAccess {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentAccessWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentAccess {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentAccessWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "UpdateDocument")]
#[serde(deny_unknown_fields)]
struct UpdateDocumentWire {
    expected_revision: u64,
    title: Option<String>,
    markdown: Option<String>,
}

impl Serialize for UpdateDocument {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        UpdateDocumentWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for UpdateDocument {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        UpdateDocumentWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "GrantDocument")]
#[serde(deny_unknown_fields)]
struct GrantDocumentWire {
    expected_revision: u64,
    permission: DocumentPermission,
}

impl Serialize for GrantDocument {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        GrantDocumentWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for GrantDocument {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        GrantDocumentWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "CreateDocumentLink")]
#[serde(deny_unknown_fields)]
struct CreateDocumentLinkWire {
    expected_revision: u64,
    permission: DocumentPermission,
    /// Caller-generated 256-bit random value. Only its digest is retained.
    token: String,
}

impl Serialize for CreateDocumentLink {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        CreateDocumentLinkWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for CreateDocumentLink {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        CreateDocumentLinkWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "CreateDocumentComment")]
#[serde(deny_unknown_fields)]
struct CreateDocumentCommentWire {
    body: String,
    document_revision: Option<u64>,
}

impl Serialize for CreateDocumentComment {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        CreateDocumentCommentWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for CreateDocumentComment {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        CreateDocumentCommentWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentShare")]
struct DocumentShareWire {
    subject: String,
    permission: DocumentPermission,
}

impl Serialize for DocumentShare {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentShareWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentShare {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentShareWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentLink")]
struct DocumentLinkWire {
    id: String,
    permission: DocumentPermission,
    created_at: String,
}

impl Serialize for DocumentLink {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentLinkWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentLink {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentLinkWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "StoredLink")]
struct StoredLinkWire {
    metadata: DocumentLink,
    token_sha256: String,
}

impl Serialize for StoredLink {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StoredLinkWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for StoredLink {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredLinkWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentRevision")]
struct DocumentRevisionWire {
    revision: u64,
    title: String,
    sha256: String,
    size_bytes: u64,
    created_at: String,
    author_subject: String,
}

impl Serialize for DocumentRevision {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentRevisionWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentRevision {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentRevisionWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "StoredRevision")]
struct StoredRevisionWire {
    metadata: DocumentRevision,
    object_key: String,
}

impl Serialize for StoredRevision {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StoredRevisionWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for StoredRevision {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        StoredRevisionWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentView")]
struct DocumentViewWire {
    id: String,
    owner_subject: String,
    title: String,
    revision: u64,
    source_revision: u64,
    sha256: String,
    size_bytes: u64,
    created_at: String,
    updated_at: String,
    origin_agent_id: Option<String>,
    access: DocumentAccess,
}

impl Serialize for DocumentView {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentViewWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentView {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentViewWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentListing", rename = "DocumentListing")]
struct DocumentListingWire {
    metadata: DocumentView,
    shares: Vec<DocumentShare>,
}

impl Serialize for DocumentListing {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentListingWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentListing {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentListingWire::deserialize(deserializer)
    }
}

#[derive(Serialize)]
#[serde(remote = "Command")]
enum CommandWire {
    Update(UpdateDocument),
    Grant(String, GrantDocument),
    Revoke(String, u64),
    Link(CreateDocumentLink),
    RevokeLink(String, u64),
    Comment(CreateDocumentComment),
    RemoveComment(String, u64),
}

impl Serialize for Command {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        CommandWire::serialize(self, serializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentSourceReservation")]
#[serde(deny_unknown_fields)]
struct DocumentSourceReservationWire {
    owner_hash: String,
    document_id: String,
    sha256: String,
    bytes: u64,
}

impl Serialize for DocumentSourceReservation {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentSourceReservationWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentSourceReservation {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentSourceReservationWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentComment")]
struct DocumentCommentWire {
    id: String,
    author_subject: String,
    body: String,
    document_revision: u64,
    created_at: String,
}

impl Serialize for DocumentComment {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentCommentWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentComment {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentCommentWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentMutation")]
struct DocumentMutationWire {
    document: DocumentView,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<DocumentComment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<DocumentLink>,
}

impl Serialize for DocumentMutation {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentMutationWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentMutation {
    // formal: no decision — Delegate to the matching wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentMutationWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "DocumentReceipt", rename = "DocumentReceipt")]
struct DocumentReceiptWire {
    fingerprint: String,
    outcome: DocumentMutation,
}

impl Serialize for DocumentReceipt {
    // formal: no decision — Delegate to the stored receipt wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentReceiptWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DocumentReceipt {
    // formal: no decision — Delegate to the stored receipt wire deserialization.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        DocumentReceiptWire::deserialize(deserializer)
    }
}

#[derive(Serialize)]
#[serde(remote = "DocumentShareView")]
struct DocumentShareViewWire {
    subject: String,
    permission: DocumentPermission,
    #[serde(skip_serializing_if = "Option::is_none")]
    display_name: Option<String>,
}

impl Serialize for DocumentShareView {
    // formal: no decision — Delegate to the matching wire serialization.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DocumentShareViewWire::serialize(self, serializer)
    }
}
