use cma_kit_mongo::majority_collection;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};

use crate::{
    inbox::{assigned_personal_number, plan_personal_allocation},
    rules::{notification_schema, notification_state_schema},
    triggers::{plan_automatic_stage, AutomaticTrigger, AvailableAction, CauseIdentity},
};

pub struct AutomaticNotifications {
    items: Collection<Document>,
    state: Collection<Document>,
    commands: Collection<Document>,
}

impl AutomaticNotifications {
    // formal: core — Bind the notification collection name to the majority handle. | rules::notification_schema
    pub fn new(database: &Database) -> Self {
        Self {
            items: majority_collection(database, notification_schema().items),
            state: majority_collection(database, notification_state_schema().read_state),
            commands: majority_collection(database, notification_schema().commands),
        }
    }

    /// Stage an automatic notice inside the transaction that publishes its cause.
    ///
    /// The producer supplies ownership and action evidence from that transaction
    /// and must propagate failures through its existing abort path. Exhaustion
    /// requires a write because the producer has already staged its latches.
    // formal: core — Upsert the exact cause and number a new notice on its original session before commit. | MongoDB transaction | Both retained observations feed the original insert stage and per-recipient allocation on the cause session. | triggers::plan_automatic_stage
    pub fn stage_automatic_notice<'a>(
        &'a self,
        session: &'a mut ClientSession,
        owner: &'a str,
        trigger: AutomaticTrigger<'a>,
        action: Option<AvailableAction<'a>>,
    ) -> impl std::future::Future<Output = mongodb::error::Result<()>> + Send + 'a {
        let write = plan_automatic_stage(owner, trigger, action);
        async move {
            let write = write.map_err(|_| {
                mongodb::error::Error::custom("credit exhaustion notice has no write plan")
            })?;
            if let Some(write) = write {
                let cause = match write.key.cause {
                    CauseIdentity::Sequence(sequence) => Bson::String(sequence.to_string()),
                    CauseIdentity::Id(id) => Bson::String(id.to_owned()),
                    CauseIdentity::BillingEpisode { owner, service, id } => {
                        Bson::Document(doc! { "owner": owner, "service": service, "id": id })
                    }
                };
                let key = doc! {
                    "kind": write.key.kind,
                    "object": write.key.object,
                    "cause": cause,
                };
                // Keep cause identity after the inbox row is pruned.
                let receipt_key = doc! { "kind": "automatic_notice", "cause": &key };
                let receipt = self
                    .commands
                    .update_one(
                        doc! { "_id": &receipt_key },
                        doc! { "$setOnInsert": { "recipient": write.recipient } },
                    )
                    .upsert(write.upsert)
                    .session(&mut *session)
                    .await?;
                if receipt.upserted_id.is_none() {
                    return Ok(());
                }
                let staged = self
                    .items
                    .update_one(
                        doc! { "_id": &key },
                        doc! { (write.insert_only): { "recipient": write.recipient } },
                    )
                    .upsert(write.upsert)
                    .session(&mut *session)
                    .await?;
                if let Some(plan) =
                    plan_personal_allocation(write.recipient, staged.upserted_id.is_some())
                {
                    let previous = self
                        .state
                        .find_one_and_update(
                            doc! { "_id": { "kind": plan.key, "subject": plan.subject } },
                            doc! { "$inc": { (plan.field): plan.increment },
                            "$setOnInsert": { "subject": plan.subject } },
                        )
                        .return_document(ReturnDocument::Before)
                        .upsert(true)
                        .session(&mut *session)
                        .await?;
                    let observed = previous
                        .as_ref()
                        .map(|row| {
                            let owner = row.get_str("subject").map_err(|_| {
                                mongodb::error::Error::custom(
                                    "personal notification allocator has no subject",
                                )
                            })?;
                            let number = row.get_i64(plan.field).map_err(|_| {
                                mongodb::error::Error::custom(
                                    "personal notification allocator has no number",
                                )
                            })?;
                            Ok::<_, mongodb::error::Error>((owner, number))
                        })
                        .transpose()?;
                    let number =
                        assigned_personal_number(plan.subject, observed).ok_or_else(|| {
                            mongodb::error::Error::custom(
                                "personal notification number is invalid or exhausted",
                            )
                        })?;
                    let numbered = self
                        .items
                        .update_one(
                            doc! { "_id": &key, "recipient": plan.subject },
                            doc! { "$set": { (plan.field): number } },
                        )
                        .session(&mut *session)
                        .await?;
                    if !super::service::presentation_claim(numbered.matched_count).map_err(
                        |_| {
                            mongodb::error::Error::custom(
                                "unexpected automatic notice update count",
                            )
                        },
                    )? {
                        return Err(mongodb::error::Error::custom(
                            "new automatic notice is missing",
                        ));
                    }
                    self.commands
                        .update_one(
                            doc! { "_id": receipt_key, "recipient": plan.subject },
                            doc! { "$set": { (plan.field): number } },
                        )
                        .session(&mut *session)
                        .await?;
                }
            }
            Ok(())
        }
    }
}
