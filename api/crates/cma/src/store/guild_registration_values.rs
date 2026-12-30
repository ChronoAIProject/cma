//! Whether a listing was told as one of an Agent that hands in the values
//! a workspace asks for, on the document of the listing. Only `true` is
//! ever written, with a listing that says so. Every other write of what
//! is told removes it, so that a version that tells no listing so leaves
//! none on record as told so.
use super::{
    held, literal, server_in, unavailable, MongoGuildRegistrationStore, LISTED, SHARE_ERASED,
    WITHDRAWAL_KEPT_SECONDS, WITHDRAWN,
};
use cma_trigger::guild_shares::{
    work::{GuildRegistration, GuildTold},
    GuildShareError,
};
use mongodb::bson::doc;

impl MongoGuildRegistrationStore {
    /// Records what is about to be told. `values` says whether a listing
    /// says that the Agent hands in the values a workspace asks for.
    pub(super) async fn intending(
        &self,
        claimed: &GuildRegistration,
        told: &GuildTold,
        values: bool,
    ) -> Result<bool, GuildShareError> {
        let mut held = held(claimed)?;
        let change = match told {
            GuildTold::Listed { availability } => {
                held.insert(SHARE_ERASED, doc! {"$ne":true});
                let mut said = doc! {"told":literal(LISTED),
                "availability":literal(availability.as_str()),"confirmed":false};
                let mut gone = vec!["expire_at"];
                match values {
                    true => drop(said.insert("values", true)),
                    false => gone.push("values"),
                }
                vec![doc! {"$set":said}, doc! {"$unset":gone}]
            }
            // The time it is kept at most runs from the first time it set
            // out to be taken back.
            GuildTold::Withdrawn => vec![
                doc! {"$set":{"told":literal(WITHDRAWN),"confirmed":false,"expire_at":
                {"$ifNull":["$expire_at",server_in(WITHDRAWAL_KEPT_SECONDS)]}}},
                doc! {"$unset":["availability","agent_ref","values"]},
            ],
        };
        let written = self.rows.update_one(held, change).await;
        Ok(written.map_err(unavailable)?.matched_count == 1)
    }

    /// Makes due now every listing whose document says otherwise of
    /// values than `valued`, unless it is waiting out a failure.
    pub(super) async fn unlike_hastened(&self, valued: bool) -> Result<(), GuildShareError> {
        let unlike = match valued {
            true => doc! {"$ne":true},
            false => doc! {"$eq":true},
        };
        self.rows
            .update_many(
                doc! {"told":LISTED,"attempts":0_i64,"values":unlike},
                vec![doc! {"$set":{"due_at":{"$min":["$due_at","$$NOW"]}}}],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}
