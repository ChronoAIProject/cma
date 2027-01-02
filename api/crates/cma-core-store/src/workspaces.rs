//! Mongo persistence for workspace aggregates.

use futures_util::TryStreamExt;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::ids::{SandboxId, WorkspaceId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{ProvisioningExecution, Workspace, WorkspaceOrigin};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

use cma_kit_mongo::transactions::is_duplicate_key;
use cma_kit_mongo::{record_bson, signed};

use crate::work_lease_update::{replacement, OWN_RUNTIME_VERSIONS};
use crate::work_schema::envelope;
use crate::worktrees::rules::{
    cas_matched_one, classify_unmatched_write, finish_page, page_read_limit, permits_create,
    WorktreeMiss,
};
use crate::{work_claim_authority, CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{
    candidate_plan, name_release, optional_text_agrees, origin_index_agrees, origin_name,
    save_route, workspace_counters_agree, workspace_row_agrees, workspace_shard_agrees,
    workspace_texts_agree, CandidateField, OriginKind, SaveRoute, StoredColumn, WorkspaceCounters,
    WorkspaceRowColumns, WorkspaceSave, WorkspaceTexts,
};

// The existing unique index and capacity query both use the top-level
// removed_at projection. Keep the Failed record and its lifecycle history.
// formal: core — Release the live name at removal or at a discarded initialization. | Workspace aggregate | Project the status, the failure class and both times. | workspaces::rules::name_release
fn reservation_release(workspace: &Workspace) -> Option<&str> {
    name_release(
        workspace.removed_at.as_deref(),
        workspace.status,
        workspace
            .failed
            .as_ref()
            .map(|failure| failure.class.as_str()),
        Workspace::INITIALIZATION_DISCARDED_CLASS,
        &workspace.work.ready_at,
    )
}

// formal: no decision — Return the literal index models.
pub fn workspace_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "name": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_sandbox_name_live".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "removed_at": Bson::Null })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "origin_index": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_sandbox_profile_origin".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "sandbox_profile" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "origin_launch_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_sandbox_trigger_origin".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "trigger" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1, "origin_operation_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_sandbox_lifecycle_origin".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "lifecycle" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "work_pending": 1, "work_ready_at": 1, "work_lease_expires_at": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_due_work".to_string())
                    .build(),
            )
            .build(),
        // Maintenance fences every child, including removed and manual Workspaces.
        // None of the partial indexes above covers that complete-child lookup.
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_sandbox".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "shard_id": 1, "work_pending": 1, "work_ready_at": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("workspaces_shard_due_work".to_string())
                    .build(),
            )
            .build(),
    ]
}

// formal: core — Write the row with every query column that repeats the record. | BSON serializer | Serialize the aggregate and copy its fields to the columns. Also decided by workspaces::rules::origin_name, cma_kit_mongo::integer::signed_value. | workspaces::rules::name_release
pub fn workspace_document(workspace: &Workspace) -> Result<Document, SandboxStoreError> {
    let origin = origin_columns(&workspace.origin);
    Ok(doc! {
        "_id": workspace.id.as_str(),
        "document_schema_version": envelope::version(workspace.work.authority_protocol, false),
        "sandbox_id": workspace.sandbox_id.as_str(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str())),
        "owner": workspace.owner.as_str(),
        "name": &workspace.name,
        "origin_type": origin.name,
        "origin_index": origin.index.map(i64::from),
        "origin_launch_id": origin.launch,
        "origin_operation_id": origin.operation,
        "status": record_bson(&workspace.status).map_err(SandboxStoreError::Corrupt)?,
        "removed_at": reservation_release(workspace),
        "work_pending": workspace.has_pending_operation(),
        "work_ready_at": &workspace.work.ready_at,
        "work_lease_expires_at": lease_expiry(workspace),
        "next_worktree_number": signed(
            workspace.next_worktree_number,
            "workspace next worktree number",
        )
        .map_err(SandboxStoreError::Corrupt)?,
        "revision": signed(workspace.revision, "workspace revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(workspace).map_err(SandboxStoreError::Corrupt)?,
    })
}

// formal: core — Decode the record and check its query columns. | BSON Document and Serde | Check the envelope before the columns. Also decided by workspaces::rules::optional_text_agrees, workspaces::rules::origin_index_agrees, workspaces::rules::workspace_shard_agrees, workspaces::rules::workspace_counters_agree. | workspaces::rules::workspace_texts_agree
pub fn read_workspace(document: &Document) -> Result<Workspace, SandboxStoreError> {
    let workspace: Workspace = envelope::read(document).map_err(SandboxStoreError::Corrupt)?;
    validate_workspace_record(document, workspace)
}

// formal: core — Take the record out of a listed row with the same checks. | BSON Document and Serde | Check the envelope before the columns. Also decided by workspaces::rules::optional_text_agrees, workspaces::rules::origin_index_agrees, workspaces::rules::workspace_shard_agrees, workspaces::rules::workspace_counters_agree. | workspaces::rules::workspace_texts_agree
pub fn read_list_workspace(document: &mut Document) -> Result<Workspace, SandboxStoreError> {
    let workspace = envelope::take_record(document).map_err(SandboxStoreError::Corrupt)?;
    validate_workspace_record(document, workspace)
}

// formal: core — Refuse a row whose query columns disagree with its record. | BSON Document | Read every column only in the type that the writer uses. Also decided by workspaces::rules::optional_text_agrees, workspaces::rules::origin_index_agrees, workspaces::rules::workspace_shard_agrees, workspaces::rules::workspace_counters_agree, workspaces::rules::workspace_texts_agree. | workspaces::rules::workspace_row_agrees
fn validate_workspace_record(
    document: &Document,
    workspace: Workspace,
) -> Result<Workspace, SandboxStoreError> {
    let origin = origin_columns(&workspace.origin);
    let revision =
        signed(workspace.revision, "workspace revision").map_err(SandboxStoreError::Corrupt)?;
    let next_worktree = signed(
        workspace.next_worktree_number,
        "workspace next worktree number",
    )
    .map_err(SandboxStoreError::Corrupt)?;
    let stored = WorkspaceTexts {
        id: document.get_str("_id").ok(),
        sandbox: document.get_str("sandbox_id").ok(),
        owner: document.get_str("owner").ok(),
        name: document.get_str("name").ok(),
        origin: document.get_str("origin_type").ok(),
        status: document.get_str("status").ok(),
        ready_at: document.get_str("work_ready_at").ok(),
    };
    let value = WorkspaceTexts {
        id: workspace.id.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
        name: workspace.name.as_str(),
        origin: origin.name,
        status: workspace.status.name(),
        ready_at: workspace.work.ready_at.as_str(),
    };
    let counters = WorkspaceCounters {
        next_worktree: document.get_i64("next_worktree_number").ok(),
        revision: document.get_i64("revision").ok(),
        pending: document.get_bool("work_pending").ok(),
    };
    let expected = WorkspaceCounters {
        next_worktree,
        revision,
        pending: workspace.has_pending_operation(),
    };
    let text =
        |field, value, may_be_absent| optional_text_matches(document, field, value, may_be_absent);
    let columns = WorkspaceRowColumns {
        texts: workspace_texts_agree(stored, value),
        shard: shard_matches(document, workspace.sandbox_id.as_str()),
        origin_index: origin_index_matches(document, origin.index),
        origin_launch: text("origin_launch_id", origin.launch, false),
        origin_operation: text("origin_operation_id", origin.operation, true),
        removed_at: text("removed_at", reservation_release(&workspace), false),
        lease_expiry: text("work_lease_expires_at", lease_expiry(&workspace), false),
        counters: workspace_counters_agree(counters, expected),
    };
    if !workspace_row_agrees(columns) {
        return Err(SandboxStoreError::Corrupt(
            "workspace query fields disagree with its aggregate".into(),
        ));
    }
    Ok(workspace)
}

// formal: no decision — Read the expiry of the ordinary lease.
fn lease_expiry(workspace: &Workspace) -> Option<&str> {
    workspace
        .work
        .lease
        .as_ref()
        .map(|lease| lease.expires_at.as_str())
}

// formal: core — Compare one optional text column with the record. | BSON Document | Report an absent, null, text or foreign value. | workspaces::rules::optional_text_agrees
fn optional_text_matches(
    document: &Document,
    field: &str,
    value: Option<&str>,
    may_be_absent: bool,
) -> bool {
    let stored = match document.get(field) {
        None => StoredColumn::Absent,
        Some(Bson::Null) => StoredColumn::Null,
        Some(Bson::String(text)) => StoredColumn::Value(text.as_str()),
        Some(_) => StoredColumn::Other,
    };
    optional_text_agrees(stored, value, may_be_absent)
}

// formal: core — Compare the profile index with the record. | BSON Document | Read only the 64-bit integer that the writer stores. | workspaces::rules::origin_index_agrees
fn origin_index_matches(document: &Document, index: Option<u16>) -> bool {
    let stored = match document.get("origin_index") {
        None => StoredColumn::Absent,
        Some(Bson::Null) => StoredColumn::Null,
        Some(Bson::Int64(index)) => StoredColumn::Value(*index),
        Some(_) => StoredColumn::Other,
    };
    origin_index_agrees(stored, index)
}

// formal: core — Compare the shard with the one of the Sandbox. | BSON Document | Read both integer widths as one number. | workspaces::rules::workspace_shard_agrees
fn shard_matches(document: &Document, sandbox: &str) -> bool {
    let stored = match document.get("shard_id") {
        None => StoredColumn::Absent,
        Some(Bson::Null) => StoredColumn::Null,
        Some(Bson::Int32(shard)) => StoredColumn::Value(i64::from(*shard)),
        Some(Bson::Int64(shard)) => StoredColumn::Value(*shard),
        Some(_) => StoredColumn::Other,
    };
    workspace_shard_agrees(stored, layer2_core::sandbox_shard_id(sandbox))
}

// formal: core — Render the same columns without the row identity. | BSON Document | The rule decides in workspace_document. | workspaces::rules::name_release
pub fn workspace_replacement_fields(workspace: &Workspace) -> Result<Document, SandboxStoreError> {
    let mut document = workspace_document(workspace)?;
    document.remove("_id");
    Ok(document)
}

// formal: core — Select the exact observed Workspace inside the scope at its lease deadline. | BSON Document | Write the proved plan with the observed values. Also decided by work_claim_authority::rules::acquisition_deadline, cma_kit_mongo::integer::signed_value. | workspaces::rules::candidate_plan
pub fn scoped_claim_filter(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<Workspace>,
    lease_expires_at: &str,
) -> Result<Document, SandboxStoreError> {
    let expected = &candidate.id;
    let revision =
        signed(expected.revision, "Workspace revision").map_err(SandboxStoreError::Corrupt)?;
    let fields = workspace_replacement_fields(expected)?;
    let record = fields
        .get_document("record")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let work = record
        .get_document("work")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let parent = candidate.sandbox_id.as_str();
    let shard = i32::from(candidate.shard_id);
    let value = |field| -> Bson {
        match field {
            CandidateField::Id => expected.id.as_str().into(),
            CandidateField::Version => DOCUMENT_SCHEMA_VERSION.into(),
            CandidateField::Shard => shard.into(),
            CandidateField::Sandbox | CandidateField::RecordSandbox => parent.into(),
            CandidateField::Owner | CandidateField::RecordOwner => expected.owner.as_str().into(),
            CandidateField::Revision | CandidateField::RecordRevision => revision.into(),
            CandidateField::Status => fields.get("status").cloned().unwrap_or(Bson::Null),
            CandidateField::RecordWork => work.clone().into(),
        }
    };
    let path = |field| match field {
        CandidateField::Id => "_id",
        CandidateField::Version => "document_schema_version",
        CandidateField::Shard => "shard_id",
        CandidateField::Sandbox => "sandbox_id",
        CandidateField::RecordSandbox => "record.sandbox_id",
        CandidateField::Owner => "owner",
        CandidateField::RecordOwner => "record.owner",
        CandidateField::Revision => "revision",
        CandidateField::RecordRevision => "record.revision",
        CandidateField::Status => "status",
        CandidateField::RecordWork => "record.work",
    };
    let plan = candidate_plan();
    let mut row = plan
        .matched
        .map(|field| (path(field).to_owned(), value(field)))
        .into_iter()
        .collect::<Document>();
    row.insert(
        path(plan.in_scope),
        doc! {"$eq": value(plan.in_scope), "$in": shard_ids(scope)},
    );
    for cleanup in plan.absent {
        row.insert(cleanup, doc! {"$exists": false});
    }
    let exact = plan.exact.map(|field| {
        let stored = format!("${}", path(field));
        // A text or a document could hold an expression, a number cannot.
        match value(field) {
            number @ (Bson::Int32(_) | Bson::Int64(_)) => doc! {"$eq": [stored, number]},
            literal => doc! {"$eq": [stored, {"$literal": literal}]},
        }
    });
    row.insert("$expr", doc! {"$and": exact.to_vec()});
    Ok(envelope::query(doc! {"$and":[
        row,
        work_claim_authority::eligible(lease_expires_at)?,
    ]}))
}

// formal: no decision — Copy the scope buckets as BSON integers.
pub fn shard_ids(scope: &WorkScope<'_>) -> Vec<i32> {
    scope.buckets.iter().copied().map(i32::from).collect()
}

/// The stored name of an origin and its own identity.
pub(crate) struct OriginColumns<'a> {
    pub(crate) name: &'static str,
    pub(crate) index: Option<u16>,
    pub(crate) launch: Option<&'a str>,
    pub(crate) operation: Option<&'a str>,
}

// formal: core — Give every origin its stored name and its own identity column. | Domain enum | Copy the index, the launch or the operation only from the origin that has it. | workspaces::rules::origin_name
pub(crate) fn origin_columns(origin: &WorkspaceOrigin) -> OriginColumns<'_> {
    let (kind, index, launch, operation) = match origin {
        WorkspaceOrigin::Manual => (OriginKind::Manual, None, None, None),
        WorkspaceOrigin::SandboxProfile { index } => {
            (OriginKind::Profile, Some(*index), None, None)
        }
        WorkspaceOrigin::Trigger { launch_id } => {
            (OriginKind::Trigger, None, Some(launch_id.as_str()), None)
        }
        WorkspaceOrigin::Lifecycle { operation_id } => (
            OriginKind::Lifecycle,
            None,
            None,
            Some(operation_id.as_str()),
        ),
    };
    OriginColumns {
        name: origin_name(kind),
        index,
        launch,
        operation,
    }
}

// formal: core — Tell a missing row from a stale one after its envelope is checked. | MongoDB driver and BSON Document | Read only the stored version. Also decided by work_schema::envelope::rules::version_is_supported. | worktrees::rules::classify_unmatched_write
async fn classify_miss(
    collection: &Collection<Document>,
    id: &WorkspaceId,
) -> Result<SandboxStoreError, SandboxStoreError> {
    let retained = collection
        .find_one(doc! { "_id": id.as_str() })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .map(|document| envelope::require(&document));
    let miss = classify_unmatched_write(retained).map_err(SandboxStoreError::Corrupt)?;
    Ok(match miss {
        WorktreeMiss::Missing => SandboxStoreError::NotFound,
        WorktreeMiss::Conflict => SandboxStoreError::Conflict,
    })
}

/// The write that applies to an admitted save.
#[derive(Debug)]
pub enum WorkspaceWrite {
    /// The first Ready is committed together with its event.
    AppendReady {
        event_at: String,
        resolved_commit: String,
    },
    /// The active work authority publishes the change from the stored Workspace.
    Publish(Box<Workspace>),
    Replace,
}

/// Build the row of a new Workspace, which starts at revision one.
// formal: core — Admit only the first revision of a new Workspace. | BSON serializer | Check the revision before the row is built. | worktrees::rules::permits_create
pub fn new_workspace_document(workspace: &Workspace) -> Result<Document, SandboxStoreError> {
    if !permits_create(workspace.revision) {
        return Err(SandboxStoreError::Conflict);
    }
    workspace_document(workspace)
}

/// Select the write for one save against the stored Workspace.
// formal: core — Admit the save and select its write. | Workspace aggregates | Project both revisions, statuses and parents, the submitted Ready fields and the authority. ProvisioningExecution::validate_successor decides whether the pinned execution is kept. | workspaces::rules::save_route
pub fn select_workspace_write(
    expected_revision: u64,
    current: Workspace,
    workspace: &Workspace,
    authority: bool,
) -> Result<WorkspaceWrite, SandboxStoreError> {
    let route = save_route(WorkspaceSave {
        expected: expected_revision,
        stored_revision: current.revision,
        revision: workspace.revision,
        execution_kept: ProvisioningExecution::validate_successor(
            current.work.execution,
            workspace.work.execution,
        )
        .is_ok(),
        stored_status: current.status,
        status: workspace.status,
        stored_owner: current.owner.as_str(),
        owner: workspace.owner.as_str(),
        stored_sandbox: current.sandbox_id.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        ready_at: workspace.ready_at.as_deref(),
        resolved_commit: workspace.resolved_commit.as_deref(),
        authority,
    });
    match route {
        SaveRoute::Conflict => Err(SandboxStoreError::Conflict),
        SaveRoute::ReadyTimeMissing => Err(SandboxStoreError::InvalidTransaction(
            "ready workspace timestamp missing",
        )),
        SaveRoute::CommitMissing => Err(SandboxStoreError::InvalidTransaction(
            "ready workspace commit missing",
        )),
        SaveRoute::AppendReady {
            event_at,
            resolved_commit,
        } => Ok(WorkspaceWrite::AppendReady {
            event_at: event_at.to_owned(),
            resolved_commit: resolved_commit.to_owned(),
        }),
        SaveRoute::Publish => Ok(WorkspaceWrite::Publish(Box::new(current))),
        SaveRoute::Replace => Ok(WorkspaceWrite::Replace),
    }
}

impl CoreStore {
    // formal: core — Read one row by its identity and decode it with read_workspace. | MongoDB driver | An absent row stays absent. | workspaces::rules::workspace_texts_agree
    pub async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let row = self
            .workspace_rows()
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        match &row {
            Some(row) => read_workspace(row).map(Some),
            None => Ok(None),
        }
    }

    // formal: core — Read the stored Workspace and select the write of a save. | MongoDB driver | Refuse an absent row before the save is admitted. | workspaces::rules::save_route
    pub async fn workspace_write(
        &self,
        expected_revision: u64,
        workspace: &Workspace,
        authority: bool,
    ) -> Result<WorkspaceWrite, SandboxStoreError> {
        let current = self
            .get_workspace(&workspace.id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        select_workspace_write(expected_revision, current, workspace, authority)
    }

    // formal: core — Replace the row at its expected revision. | MongoDB driver | Keep the live lease through the shared replacement and read the row again only when none matched. Also decided by work_lease_update::rules::retain_work_step, worktrees::rules::classify_unmatched_write. | worktrees::rules::cas_matched_one
    pub async fn replace_workspace(
        &self,
        expected_revision: u64,
        workspace: &Workspace,
    ) -> Result<(), SandboxStoreError> {
        let workspaces = self.workspace_rows();
        let result = workspaces
            .update_one(
                workspace_replacement_filter(expected_revision, workspace)?,
                replacement(
                    workspace_replacement_fields(workspace)?,
                    OWN_RUNTIME_VERSIONS,
                )?,
            )
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    SandboxStoreError::Duplicate
                } else {
                    SandboxStoreError::Unavailable(error.to_string())
                }
            })?;
        if cas_matched_one(result.matched_count) {
            Ok(())
        } else {
            Err(classify_miss(&workspaces, &workspace.id).await?)
        }
    }

    // formal: core — List one bounded page in identity order. | MongoDB cursor | Request one extra row and continue only when it exists. Also decided by worktrees::rules::finish_page, workspaces::rules::workspace_texts_agree. | worktrees::rules::page_read_limit
    pub async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        let limit =
            page_read_limit(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut filter = doc! { "sandbox_id": sandbox_id.as_str() };
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let mut cursor = self
            .workspace_rows()
            .find(envelope::query(filter))
            .sort(doc! { "_id": 1 })
            .limit(limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut items = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            items.push(read_workspace(&document)?);
        }
        let (items, continuation) = finish_page(items, page.limit);
        let next = continuation.map(|index| items[index].id.0.clone());
        Ok(Page { items, next })
    }
}

/// Select the stored row at its expected revision, outside both retained cleanup admissions.
// formal: core — Bind the write to the expected signed revision. | BSON Document | Report an unstorable revision as a conflict. Also decided by cma_kit_mongo::integer::signed_value. | work_schema::envelope::rules::version_is_widened
pub fn workspace_replacement_filter(
    expected_revision: u64,
    workspace: &Workspace,
) -> Result<Document, SandboxStoreError> {
    Ok(envelope::query(doc! {
        "_id": workspace.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "owned_workspace_cleanup_admission_v1": { "$exists": false },
        "revision": signed(expected_revision, "expected workspace revision")
            .map_err(|_| SandboxStoreError::Conflict)?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_indexes_cover_live_names_durable_origins_and_due_work() {
        let indexes = workspace_indexes();
        assert_eq!(indexes[0].keys, doc! { "sandbox_id": 1, "name": 1 });
        let options = indexes[0].options.as_ref().unwrap();
        assert_eq!(options.unique, Some(true));
        assert_eq!(
            options.partial_filter_expression.as_ref(),
            Some(&doc! { "removed_at": Bson::Null })
        );
        assert_eq!(indexes[1].keys, doc! { "sandbox_id": 1, "origin_index": 1 });
        let options = indexes[1].options.as_ref().unwrap();
        assert_eq!(options.unique, Some(true));
        assert_eq!(
            options.partial_filter_expression.as_ref(),
            Some(&doc! { "origin_type": "sandbox_profile" })
        );
        assert_eq!(
            indexes[2].keys,
            doc! { "sandbox_id": 1, "origin_launch_id": 1 }
        );
        let options = indexes[2].options.as_ref().unwrap();
        assert_eq!(options.unique, Some(true));
        assert_eq!(
            options.partial_filter_expression.as_ref(),
            Some(&doc! { "origin_type": "trigger" })
        );
        assert_eq!(
            indexes[3].keys,
            doc! { "sandbox_id": 1, "origin_operation_id": 1 }
        );
        let options = indexes[3].options.as_ref().unwrap();
        assert_eq!(options.unique, Some(true));
        assert_eq!(
            options.partial_filter_expression.as_ref(),
            Some(&doc! { "origin_type": "lifecycle" })
        );
        assert_eq!(
            indexes[4].keys,
            doc! { "work_pending": 1, "work_ready_at": 1, "work_lease_expires_at": 1 }
        );
        assert_eq!(
            indexes[4].options.as_ref().unwrap().name.as_deref(),
            Some("workspaces_due_work")
        );
    }
}
