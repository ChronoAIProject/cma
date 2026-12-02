//! Session-bound writes for lifecycle documents and their asynchronous metadata.

use std::{error::Error, fmt};

use bson::{doc, Bson, Document};
use mongodb::{ClientSession, Collection};

const LEASE: &str = "op_lease";
const FENCE: &str = "op_fence";
const FENCE_PATH: &str = "op_lease.op_fence";
const FENCE_EXPRESSION: &str = "$op_lease.op_fence";
const GENERATION: &str = "runtime_generation";
const STATUS: &str = "status";
const REVISION: &str = "revision";
const TERMINAL_STATUSES: [&str; 3] = ["retired", "deleted", "removed"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransitionOutcome {
    Applied,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceCheck {
    Current,
    Superseded,
    StaleFence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreemptionOutcome {
    Applied { fence: u64 },
    Superseded,
    StaleFence,
}

/// Location of the persisted generation that authorized a metadata write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeGenerationField {
    AgentConversation,
    SandboxProvision,
}

impl RuntimeGenerationField {
    fn path(self) -> &'static str {
        match self {
            Self::AgentConversation => "record.conversation.runtime_generation",
            Self::SandboxProvision => "record.runtime.provision_generation",
        }
    }
}

#[derive(Debug)]
pub enum GuardedWriteError {
    Invalid(String),
    Mongo(mongodb::error::Error),
}

impl fmt::Display for GuardedWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => formatter.write_str(message),
            Self::Mongo(error) => error.fmt(formatter),
        }
    }
}

impl Error for GuardedWriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Mongo(error) => Some(error),
        }
    }
}

impl From<mongodb::error::Error> for GuardedWriteError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}

fn nonterminal() -> Document {
    doc! { STATUS: { "$nin": TERMINAL_STATUSES } }
}

fn touches(path: &str, protected: &str) -> bool {
    fn is_descendant(path: &str, parent: &str) -> bool {
        path.strip_prefix(parent)
            .is_some_and(|suffix| suffix.starts_with('.'))
    }

    path == protected || is_descendant(path, protected) || is_descendant(protected, path)
}

fn validate_mutation(mutation: &Document, protected: &[&str]) -> Result<(), GuardedWriteError> {
    let touches_protected = |path| protected.iter().any(|field| touches(path, field));
    for (operator, fields) in mutation {
        let Bson::Document(fields) = fields else {
            return Err(GuardedWriteError::Invalid(
                "expected an update document".into(),
            ));
        };
        if !operator.starts_with('$') {
            return Err(GuardedWriteError::Invalid(
                "expected an update operator".into(),
            ));
        }
        for (path, value) in fields {
            let rename_target = (operator == "$rename").then(|| value.as_str()).flatten();
            if touches_protected(path) || rename_target.is_some_and(touches_protected) {
                return Err(GuardedWriteError::Invalid(
                    "guarded mutation touches a protected lifecycle field".into(),
                ));
            }
        }
    }
    Ok(())
}

fn stored_fence(document: &Document) -> Result<Option<i64>, GuardedWriteError> {
    match document.get(LEASE) {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Document(lease)) => lease_fence(lease).map(Some),
        _ => Err(GuardedWriteError::Invalid("invalid stored op_lease".into())),
    }
}

fn lease_fence(lease: &Document) -> Result<i64, GuardedWriteError> {
    let fence = match lease.get(FENCE) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        _ => return Err(GuardedWriteError::Invalid("invalid stored op_fence".into())),
    };
    crate::unsigned(fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    Ok(fence)
}

async fn read_lifecycle(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
) -> Result<Option<Document>, GuardedWriteError> {
    Ok(coll
        .find_one(doc! { "_id": id })
        .projection(doc! { "_id": 0, LEASE: 1, STATUS: 1 })
        .comment(Bson::from("lifecycle.read_fence"))
        .session(session)
        .await?)
}

async fn read_fence_check(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected: Option<i64>,
) -> Result<FenceCheck, GuardedWriteError> {
    let Some(document) = read_lifecycle(coll, session, id).await? else {
        return Ok(FenceCheck::Superseded);
    };
    Ok(match stored_fence(&document)? {
        Some(current) if Some(current) != expected => FenceCheck::StaleFence,
        Some(_) => FenceCheck::Current,
        None => FenceCheck::Superseded,
    })
}

/// Verify the fence before consulting an operation receipt in the same transaction.
///
/// `Current` also permits replay after the status has advanced. A fresh write
/// must still pass the atomic status and fence predicates of [`transition_with_fence`].
pub async fn check_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
) -> Result<FenceCheck, GuardedWriteError> {
    let expected = crate::signed(expected_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    read_fence_check(coll, session, id, Some(expected)).await
}

/// Apply an operator update to the in-flight lifecycle state held by this fence.
/// Keep the lease fence on completion so a subsequent claim can advance it.
pub async fn transition_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    transition_with_fence_where(
        coll,
        session,
        id,
        expected_fence,
        expected_status,
        Document::new(),
        mutation,
    )
    .await
}

/// Conjoin an additional admission predicate with the mandatory lifecycle guards.
/// A false predicate on a current fence returns [`TransitionOutcome::Superseded`].
pub async fn transition_with_fence_where(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_fence: u64,
    expected_status: &str,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let expected = crate::signed(expected_fence, FENCE).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(&mutation, &[FENCE_PATH])?;
    let result = coll
        .update_one(
            lifecycle_filter(id, Some(expected), expected_status, predicate),
            mutation,
        )
        .comment(Bson::from("lifecycle.transition"))
        .session(&mut *session)
        .await?;
    if result.matched_count > 0 {
        return Ok(TransitionOutcome::Applied);
    }
    // Classify ordering before status so an old receipt cannot mask a stale worker.
    match read_fence_check(coll, session, id, Some(expected)).await? {
        FenceCheck::StaleFence => Ok(TransitionOutcome::StaleFence),
        FenceCheck::Current | FenceCheck::Superseded => Ok(TransitionOutcome::Superseded),
    }
}

/// Guard a steady-state admission in the caller's aggregate write.
/// Pass `None` only when the predecessor lease is absent or null.
/// The caller supplies the revision and other admission predicates, installs
/// the successor lease, and settles the command in the same session.
pub fn lifecycle_admission_filter(
    id: &str,
    expected_fence: Option<u64>,
    expected_status: &str,
    predicate: Document,
) -> Result<Document, GuardedWriteError> {
    let expected = expected_fence
        .map(|fence| crate::signed(fence, FENCE))
        .transpose()
        .map_err(GuardedWriteError::Invalid)?;
    Ok(lifecycle_filter(id, expected, expected_status, predicate))
}

fn lifecycle_filter(
    id: &str,
    expected_fence: Option<i64>,
    expected_status: &str,
    predicate: Document,
) -> Document {
    let mut conditions = vec![doc! { STATUS: expected_status }, nonterminal()];
    if !predicate.is_empty() {
        conditions.push(predicate);
    }
    let mut filter = doc! { "_id": id, "$and": conditions };
    let lease_condition = match expected_fence {
        Some(expected) => {
            filter.insert(FENCE_PATH, expected);
            // Aggregation $type rejects arrays even when they contain integers.
            doc! { "$in": [{ "$type": FENCE_EXPRESSION }, ["int", "long"]] }
        }
        None => doc! { "$in": [{ "$type": "$op_lease" }, ["missing", "null"]] },
    };
    filter.insert(
        "$expr",
        doc! { "$and": [{ "$eq": [{ "$type": "$status" }, "string"] }, lease_condition] },
    );
    filter
}

/// Take over a document in any nonterminal status and return the new fence.
/// The supplied lease replaces the old lease. A resource with no prior lease
/// starts at fence one. Use the same transaction for related quota and debt writes.
pub async fn preempt_with_fence(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    mut new_lease: Document,
    mut mutation: Document,
) -> Result<PreemptionOutcome, GuardedWriteError> {
    validate_mutation(&mutation, &[LEASE])?;
    let Some(document) = read_lifecycle(coll, session, id).await? else {
        return Ok(PreemptionOutcome::Superseded);
    };
    if document
        .get_str(STATUS)
        .is_ok_and(|status| TERMINAL_STATUSES.contains(&status))
    {
        return Ok(PreemptionOutcome::Superseded);
    }
    let current = stored_fence(&document)?;
    let next = current.unwrap_or_default().checked_add(1).ok_or_else(|| {
        GuardedWriteError::Invalid("op_fence exceeds the BSON integer range".into())
    })?;
    new_lease.insert(FENCE, next);
    if !mutation.contains_key("$set") {
        mutation.insert("$set", Document::new());
    }
    mutation
        .get_document_mut("$set")
        .expect("validated update operator")
        .insert(LEASE, new_lease);

    // The compare-and-swap binds the replacement to the fence used to compute it.
    let mut filter = doc! { "_id": id, FENCE_PATH: current };
    filter.extend(nonterminal());
    let result = coll
        .update_one(filter, mutation)
        .comment(Bson::from("lifecycle.preempt"))
        .session(&mut *session)
        .await?;
    if result.matched_count > 0 {
        let fence = crate::unsigned(next, FENCE).map_err(GuardedWriteError::Invalid)?;
        return Ok(PreemptionOutcome::Applied { fence });
    }
    match read_fence_check(coll, session, id, current).await? {
        FenceCheck::StaleFence => Ok(PreemptionOutcome::StaleFence),
        FenceCheck::Current | FenceCheck::Superseded => Ok(PreemptionOutcome::Superseded),
    }
}

/// Apply an asynchronous side write under the runtime generation that produced it.
pub async fn side_write_with_generation(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_generation: u64,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let generation =
        crate::signed(expected_generation, GENERATION).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(&mutation, &[LEASE, STATUS, GENERATION])?;
    let mut filter = doc! { "_id": id, GENERATION: generation };
    filter.extend(nonterminal());
    apply_side_write(coll, session, filter, mutation).await
}

/// Attach metadata to a terminal publication under its exact revision and
/// retained operation lease. A mismatched row supersedes the side write.
pub async fn side_write_on_terminal(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected_status: &str,
    expected_revision: u64,
    expected_lease: &Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    if !TERMINAL_STATUSES.contains(&expected_status) {
        return Err(GuardedWriteError::Invalid(
            "expected a terminal status".into(),
        ));
    }
    let fence = lease_fence(expected_lease)?;
    let revision =
        crate::signed(expected_revision, REVISION).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(
        &mutation,
        &[
            STATUS,
            REVISION,
            LEASE,
            "record.status",
            "record.revision",
            "record.op_lease",
        ],
    )?;
    let filter = doc! {
        "_id": id,
        FENCE_PATH: fence,
        "$expr": { "$and": [
            { "$eq": ["$status", { "$literal": expected_status }] },
            { "$in": [{ "$type": "$revision" }, ["int", "long"]] },
            { "$eq": ["$revision", revision] },
            { "$in": [{ "$type": FENCE_EXPRESSION }, ["int", "long"]] },
            { "$eq": ["$op_lease", { "$literal": expected_lease }] },
        ] },
    };
    apply_side_write(coll, session, filter, mutation).await
}

/// Apply a metadata write for a persisted Agent or Sandbox generation.
/// The caller's owner, lineage, revision, and claim predicates are evaluated
/// in the same update as the generation and nonterminal status.
pub async fn side_write_with_generation_where(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let filter =
        side_write_generation_filter(id, field, expected_generation, predicate, &mutation)?;
    apply_side_write(coll, session, filter, mutation).await
}

/// Build the same metadata guard for an update owned by a transaction wrapper.
/// Submit the unchanged mutation with this filter in that transaction. A
/// zero-match update supersedes the result and its companion writes.
pub fn side_write_generation_filter(
    id: &str,
    field: RuntimeGenerationField,
    expected_generation: u64,
    predicate: Document,
    mutation: &Document,
) -> Result<Document, GuardedWriteError> {
    let path = field.path();
    let generation =
        crate::signed(expected_generation, path).map_err(GuardedWriteError::Invalid)?;
    validate_mutation(
        mutation,
        &[
            LEASE,
            STATUS,
            GENERATION,
            "record.op_lease",
            "record.status",
            RuntimeGenerationField::AgentConversation.path(),
            RuntimeGenerationField::SandboxProvision.path(),
        ],
    )?;
    let mut conditions = vec![nonterminal()];
    if !predicate.is_empty() {
        conditions.push(predicate);
    }
    let generation_expr = format!("${path}");
    Ok(doc! {
        "_id": id,
        path: generation,
        "$and": conditions,
        "$expr": { "$and": [
            { "$eq": [{ "$type": "$status" }, "string"] },
            { "$in": [{ "$type": generation_expr }, ["int", "long"]] },
        ] },
    })
}

async fn apply_side_write(
    coll: &Collection<Document>,
    session: &mut ClientSession,
    filter: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let result = coll
        .update_one(filter, mutation)
        .comment(Bson::from("lifecycle.side_write"))
        .session(session)
        .await?;
    Ok(if result.matched_count > 0 {
        TransitionOutcome::Applied
    } else {
        TransitionOutcome::Superseded
    })
}

/// Build a lifecycle transition future with mandatory fence and status predicates.
#[macro_export]
macro_rules! guarded_update {
    ($coll:expr, $session:expr, $id:expr, $fence:expr, $status:expr, $mutation:expr $(,)?) => {
        $crate::guarded::transition_with_fence($coll, $session, $id, $fence, $status, $mutation)
    };
}

#[cfg(test)]
#[path = "guarded_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "guarded_mongo_tests.rs"]
mod mongo_tests;
