//! What is noted on a share's record from outside the rounds that tell
//! its workspace: that it could not start work, that its workspace's open
//! work was looked for, and that the workspace said something changed.
//!
//! What must reach the rounds at once ends the claim on the record and
//! moves its number on, so that whoever was working on it writes nothing
//! more over what was noted.
//!
//! A workspace's records are found without an index. There is one
//! document for each share.
use super::{literal, millis, server_in, unavailable, MongoGuildRegistrationStore, LISTED};
use cma_trigger::guild_shares::{
    work::{
        cool_seconds, GuildAvailability, GuildListed, GuildRoster, SWEEP_CLAIM_SECONDS,
        SWEEP_SECONDS,
    },
    GuildShareError, GuildShareId,
};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Bson, DateTime, Document};

/// The longest run of work a share could not start that makes its wait
/// longer.
const COOL_STEPS: u32 = 8;

/// The claim on a record ends, and it is due now.
fn due_now() -> Document {
    doc! {"due_at":"$$NOW","lease_until":"$$NOW","claim":{"$add":["$claim",1_i64]}}
}

/// The shares the workspace was last told take work.
fn open(guild_workspace_id: &str) -> Document {
    doc! {"guild_workspace_id":guild_workspace_id,"told":LISTED,
    "availability":GuildAvailability::Active.as_str(),"agent_ref":{"$type":"string"}}
}

impl MongoGuildRegistrationStore {
    async fn note(&self, of: Document, change: Document) -> Result<(), GuildShareError> {
        self.rows
            .update_many(of, vec![doc! {"$set":change}])
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl GuildRoster for MongoGuildRegistrationStore {
    async fn listed(&self, guild_workspace_id: &str) -> Result<Vec<GuildListed>, GuildShareError> {
        let never = DateTime::from_millis(0);
        let cooling = doc! {"$gt":[{"$ifNull":["$cool_until",never]},"$$NOW"]};
        let shown = vec![
            doc! {"$match":open(guild_workspace_id)},
            doc! {"$project":{"agent_ref":1,"cooling":cooling}},
        ];
        let mut found = self.rows.aggregate(shown).await.map_err(unavailable)?;
        let mut listed = Vec::new();
        while let Some(row) = found.try_next().await.map_err(unavailable)? {
            let read = (
                row.get_str("_id"),
                row.get_str("agent_ref"),
                row.get_bool("cooling"),
            );
            let (Ok(id), Ok(agent_ref), Ok(cooling)) = read else {
                return Err(GuildShareError::Unavailable);
            };
            listed.push(GuildListed {
                share_id: GuildShareId(id.to_owned()),
                agent_ref: agent_ref.to_owned(),
                cooling,
            });
        }
        Ok(listed)
    }

    async fn sweep(&self) -> Result<Option<String>, GuildShareError> {
        let never = DateTime::from_millis(0);
        let due = doc! {"told":LISTED,"availability":GuildAvailability::Active.as_str(),
        "confirmed":true,"agent_ref":{"$type":"string"},
        "$expr":{"$lte":[{"$ifNull":["$sweep_due",never]},"$$NOW"]}};
        let claimed = doc! {"sweep_due":server_in(SWEEP_CLAIM_SECONDS)};
        // The one due longest, and before it those never looked for.
        let found = self
            .rows
            .find_one_and_update(due, vec![doc! {"$set":claimed.clone()}])
            .sort(doc! {"sweep_due":1})
            .await
            .map_err(unavailable)?;
        let Some(found) = found else {
            return Ok(None);
        };
        let workspace = found.get_str("guild_workspace_id");
        let workspace = workspace.map_err(|_| GuildShareError::Unavailable)?;
        self.note(doc! {"guild_workspace_id":workspace}, claimed)
            .await?;
        Ok(Some(workspace.to_owned()))
    }

    async fn swept(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
        let next = doc! {"sweep_due":server_in(SWEEP_SECONDS)};
        self.note(doc! {"guild_workspace_id":guild_workspace_id}, next)
            .await
    }

    async fn look(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
        let now = doc! {"sweep_due":"$$NOW"};
        self.note(doc! {"guild_workspace_id":guild_workspace_id}, now)
            .await
    }

    async fn recheck(
        &self,
        guild_workspace_id: &str,
        reconnected: bool,
    ) -> Result<(), GuildShareError> {
        let mut noted = due_now();
        noted.insert("sweep_due", "$$NOW");
        if reconnected {
            noted.insert("reconnected", true);
        }
        self.note(doc! {"guild_workspace_id":guild_workspace_id}, noted)
            .await
    }

    async fn question(
        &self,
        guild_workspace_id: &str,
        agent_ref: &str,
    ) -> Result<(), GuildShareError> {
        let asked = doc! {"hints":{"$add":[{"$ifNull":["$hints",0_i64]},1_i64]},
        "due_at":{"$min":["$due_at","$$NOW"]}};
        let of = doc! {"guild_workspace_id":guild_workspace_id,"agent_ref":agent_ref};
        self.note(of, asked).await
    }

    async fn cool(&self, share: &GuildShareId, run_id: &str) -> Result<(), GuildShareError> {
        let waits: Vec<Bson> = (0..=COOL_STEPS)
            .map(|step| Bson::Int64(millis(cool_seconds(step))))
            .collect();
        let step = doc! {"$ifNull":["$cool_step",0_i64]};
        let wait = doc! {"$arrayElemAt":[waits,{"$min":[step.clone(),i64::from(COOL_STEPS)]}]};
        let mut noted = due_now();
        noted.extend(doc! {"cool_until":{"$add":["$$NOW",wait]},
        "cool_step":{"$min":[{"$add":[step,1_i64]},i64::from(COOL_STEPS)]},
        "cooled_for":literal(run_id)});
        // The same work is counted once.
        let of = doc! {"_id":share.as_str(),"cooled_for":{"$ne":run_id}};
        self.note(of, noted).await
    }

    async fn warmed(&self, share: &GuildShareId) -> Result<(), GuildShareError> {
        self.rows
            .update_one(
                doc! {"_id":share.as_str(),"cool_step":{"$gt":0_i64}},
                doc! {"$set":{"cool_step":0_i64}},
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}
