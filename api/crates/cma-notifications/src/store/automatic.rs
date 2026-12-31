use cma_kit_mongo::majority_collection;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, Database,
};

use crate::triggers::{plan_automatic_upsert, AutomaticTrigger, AvailableAction, CauseIdentity};

pub struct AutomaticNotifications {
    items: Collection<Document>,
}

impl AutomaticNotifications {
    // formal: core — Bind the notification collection name to the majority handle. | rules::notification_schema
    pub fn new(database: &Database) -> Self {
        Self {
            items: majority_collection(database, crate::rules::notification_schema().items),
        }
    }

    /// Stage an automatic notice inside the transaction that publishes its cause.
    ///
    /// The producer supplies ownership and action evidence from that transaction
    /// and must propagate driver failures through its existing abort/retry path.
    // formal: core — Apply one upsert from the exact notification plan to the cause's session. | triggers::plan_automatic_upsert
    pub fn stage_automatic_notice<'a>(
        &'a self,
        session: &'a mut ClientSession,
        owner: &'a str,
        trigger: AutomaticTrigger<'a>,
        action: Option<AvailableAction<'a>>,
    ) -> impl std::future::Future<Output = mongodb::error::Result<()>> + Send + 'a {
        let write = plan_automatic_upsert(owner, trigger, action);
        async move {
            if let Some(write) = write {
                let cause = match write.key.cause {
                    CauseIdentity::Sequence(sequence) => Bson::String(sequence.to_string()),
                    CauseIdentity::Id(id) => Bson::String(id.to_owned()),
                    CauseIdentity::BillingEpisode { owner, service, id } => {
                        Bson::Document(doc! { "owner": owner, "service": service, "id": id })
                    }
                };
                self.items
                    .update_one(
                        doc! { "_id": {
                            "kind": write.key.kind,
                            "object": write.key.object,
                            "cause": cause,
                        }},
                        doc! { (write.insert_only): {
                            "recipient": write.recipient,
                        }},
                    )
                    .upsert(write.upsert)
                    .session(session)
                    .await?;
            }
            Ok(())
        }
    }
}
