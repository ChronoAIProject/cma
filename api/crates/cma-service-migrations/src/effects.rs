//! Exact DDL admission and acknowledgement fence for service migrations.
use super::*;
use crate::{ledger::Lease, transaction};
use mongodb::ClientSession;

#[derive(Clone)]
struct Execution {
    runner: Runner,
    lease: Lease,
}
tokio::task_local! { static CURRENT: Execution; }

pub(super) async fn scope<T>(
    runner: Runner,
    lease: Lease,
    future: impl std::future::Future<Output = T>,
) -> T {
    CURRENT.scope(Execution { runner, lease }, future).await
}
pub(super) fn active() -> bool {
    CURRENT.try_with(|_| ()).is_ok()
}
/// Renew the current migration lease during a scan between durable effects.
pub async fn check_fence() -> mongodb::error::Result<()> {
    if let Ok(context) = CURRENT.try_with(Clone::clone) {
        context
            .runner
            .renew(&context.lease)
            .await
            .map_err(mongodb::error::Error::custom)?;
    }
    Ok(())
}

/// Commit data writes only if the same execution still owns the service lease.
/// Writing the lock in the transaction makes a concurrent takeover conflict.
pub(super) async fn fenced_transaction<T>(
    db: &Database,
    operation: &'static str,
    body: impl AsyncFnOnce(&mut ClientSession) -> Result<T>,
) -> Result<T> {
    let context = CURRENT
        .try_with(Clone::clone)
        .map_err(|_| "migration execution scope required")?;
    if db.name() != context.runner.db.name() {
        return Err("migration database changed");
    }
    let mut session = transaction::start(db).await?;
    let result = async {
        let value = body(&mut session).await?;
        let mut filter = context.runner.lease_filter(&context.lease);
        filter.insert("pending", false);
        let renewed = context
            .runner
            .rows
            .update_one(
                filter,
                vec![doc! {"$set": {"expires_at": {"$add": ["$$NOW", LEASE_MS]}}}],
            )
            .session(&mut session)
            .await
            .map_err(database_error)?;
        if renewed.matched_count != 1 {
            return Err("migration lease lost");
        }
        Ok(value)
    }
    .await;
    match result {
        Ok(value) => transaction::commit(session).await.map(|()| value),
        Err(reason) => Err(transaction::abort_after(session, operation, reason).await),
    }
}
/// Preserve the original driver's result; migration-only metadata never enters
/// schema records. An unresolved dispatch holds the service ledger barrier.
pub async fn effect<T>(
    db: &Database,
    descriptor: Document,
    future: impl std::future::Future<Output = mongodb::error::Result<T>>,
) -> mongodb::error::Result<T> {
    let Ok(context) = CURRENT.try_with(Clone::clone) else {
        return future.await;
    };
    if db.name() != context.runner.db.name() {
        return Err(mongodb::error::Error::custom("migration database changed"));
    }
    let mut digest = Sha256::new();
    digest.update(
        mongodb::bson::serialize_to_vec(&descriptor).map_err(mongodb::error::Error::custom)?,
    );
    let digest = format!("{:x}", digest.finalize());
    let label = descriptor
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| mongodb::error::Error::custom("empty migration effect"))?;
    context
        .runner
        .begin_effect(&context.lease, &digest, &label, &descriptor)
        .await
        .map_err(mongodb::error::Error::custom)?;
    context
        .runner
        .renew(&context.lease)
        .await
        .map_err(mongodb::error::Error::custom)?;
    let renew = async {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            context
                .runner
                .renew(&context.lease)
                .await
                .map_err(mongodb::error::Error::custom)?;
        }
    };
    // The command may hold a connection until its future is polled again.
    // Poll renewal alongside it so pool pressure cannot suspend that command.
    let result = tokio::select! {
        biased;
        result = renew => result,
        result = future => result,
    };
    // A definite server refusal has no remaining dispatch continuation. The
    // generic migration can re-inspect and resume after such a reply.
    let reply = match &result {
        Ok(_) => crate::effect_outcome::EffectReply::Succeeded,
        Err(error) => crate::effect_outcome::EffectReply::DriverError {
            server_refusal: matches!(
                error.kind.as_ref(),
                mongodb::error::ErrorKind::Command(_)
                    | mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(_))
            ),
            unknown_commit: error.contains_label("UnknownTransactionCommitResult"),
            retryable_write: error.contains_label("RetryableWriteError"),
        },
    };
    if let Some(outcome) = crate::effect_outcome::effect_outcome(reply) {
        context
            .runner
            .end_effect(&context.lease, &digest, outcome)
            .await
            .map_err(mongodb::error::Error::custom)?;
    }
    result
}
pub async fn command(db: &Database, mut command: Document) -> mongodb::error::Result<Document> {
    if CURRENT.try_with(|_| ()).is_ok() {
        command.insert("writeConcern", doc! {"w":"majority"});
    }
    effect(db, command.clone(), async {
        let response = db.run_command(command).await?;
        if response.contains_key("writeConcernError") {
            return Err(mongodb::error::Error::custom(
                "migration command acknowledgement uncertain",
            ));
        }
        Ok(response)
    })
    .await
}
