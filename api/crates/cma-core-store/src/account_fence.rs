//! Same-session fence shared by Account deletion and protected admissions.

use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession, Database,
};

#[doc(hidden)]
pub mod rules;

/// Account implements the deletion read. Application composition supplies it
/// to the transaction that already owns the session.
#[async_trait::async_trait]
pub trait AccountDeletionFence: Send + Sync {
    async fn fence_subject_in_session(
        &self,
        database: &Database,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool, Error>;
}

/// Write the admission fence before Account reads deletion standing.
// formal: core — Apply the exact subject admission upsert on the caller's session. | MongoDB | Encode the original update plan and forward the driver's error. | account_fence::rules::subject_fence
pub async fn write_subject_admission_fence_in_session(
    database: &Database,
    subject: &SubjectId,
    session: &mut ClientSession,
) -> Result<(), Error> {
    let plan = rules::subject_fence(subject.as_str());
    database
        .collection::<Document>(plan.collection)
        .update_one(
            doc! {(plan.subject_key): plan.subject},
            doc! {
                (plan.increment_operator): {(plan.fence_key): plan.increment},
                (plan.insert_operator): {(plan.schema_key): plan.schema},
            },
        )
        .upsert(plan.upsert)
        .session(session)
        .await?;
    Ok(())
}
