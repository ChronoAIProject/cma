//! Erase Guild shares atomically with the deadline of what the workspaces
//! were told of them, which names the share and outlives it.
use super::Error;
use crate::store::durability::majority_collection;
use crate::store::{
    guild_registrations,
    guild_shares::COLLECTION,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use mongodb::{
    bson::{Bson, Document},
    Database,
};

pub(in crate::store) async fn erase_guild_shares(
    db: &Database,
    ids: &[Bson],
    filter: Document,
) -> Result<u64, Error> {
    let shares = majority_collection::<Document>(db, COLLECTION);
    let told = guild_registrations::COLLECTION;
    if super::optional::absent(db, told, Some(false)).await? {
        // No workspace was ever told of a share.
        return Ok(shares.delete_many(filter).await?.deleted_count);
    }
    let mut session = db.client().start_session().await?;
    start_transaction(&mut session).await?;
    // A share read before this commits may still be about to be listed.
    // Its record is marked in the same transaction, so that listing is
    // refused and the deadline stays.
    let marked = guild_registrations::shares_erased(db, &mut session, ids).await;
    let result = match marked {
        Ok(()) => shares
            .delete_many(filter)
            .session(&mut session)
            .await
            .map(|deleted| deleted.deleted_count)
            .map_err(Error::from),
        Err(error) => Err(super::optional::failure(error, told, "update")),
    };
    let removed = match result {
        Ok(removed) => removed,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    if !matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ) {
        return Err(Error::Store(
            "Guild share erasure transaction outcome unresolved".into(),
        ));
    }
    Ok(removed)
}
