//! Connect the producer's validated transaction records to Notifications.

pub(super) mod routes;

#[cfg(test)]
mod publisher_tests;

use cma_core_store::notice_publication::{NoticePublication, NoticePublicationSink};
use cma_notifications::{
    store::AutomaticNotifications,
    triggers::{
        pending_publication_requests, plan_published_notice, ApprovalChange, PublishedCause,
        ResourceObservation,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::AgentLogKind;
use mongodb::{ClientSession, Database};

pub(super) struct Publisher {
    notices: AutomaticNotifications,
    database: Database,
}

impl Publisher {
    // formal: blocked — Require the registered notification collection before binding its majority handle. | MongoDB collection listing | Use the collection named by notification_schema and keep the listing error or absent collection refusal. | composition::notifications::publisher_tests::publisher_uses_the_exact_owner_and_cause_transaction
    pub(super) async fn open(database: &Database) -> Result<Self, String> {
        let collection = cma_notifications::rules::notification_schema().items;
        database
            .list_collection_names()
            .filter(mongodb::bson::doc! { "name": collection })
            .await
            .map_err(|error| format!("automatic notification schema unavailable: {error}"))?
            .first()
            .ok_or_else(|| "automatic notifications require the notification schema".to_owned())?;
        Ok(Self {
            notices: AutomaticNotifications::new(database),
            database: database.clone(),
        })
    }

    // formal: blocked — Stage only the planned notice after fencing its exact owner against Account erasure. | MongoDB transaction and Notifications rule | Pass the original pre-image, post-image and cause to plan_published_notice. Use the returned owner, trigger and action in the caller session. | composition::notifications::publisher_tests::publisher_uses_the_exact_owner_and_cause_transaction
    async fn stage_publication(
        &self,
        session: &mut ClientSession,
        before: ResourceObservation<'_>,
        after: ResourceObservation<'_>,
        cause: PublishedCause<'_>,
    ) -> mongodb::error::Result<()> {
        if let Some(plan) = plan_published_notice(before, after, cause) {
            if crate::store::account_deletions::fence_subject_in_session(
                &self.database,
                &layer2_core::SubjectId::new(plan.owner),
                session,
            )
            .await?
            {
                return Ok(());
            }
            self.notices
                .stage_automatic_notice(session, plan.owner, plan.trigger, Some(plan.action))
                .await?;
        }
        Ok(())
    }
}

impl NoticePublicationSink for Publisher {
    // formal: blocked — Project the original publication records into the Notifications rule in the supplied transaction. | Async publication sink and Notifications rules | Preserve the exact before and after records. Pass every new Agent log change to pending_publication_requests and stage the retained requests in its key order using the original session. | composition::notifications::publisher_tests::publisher_uses_the_exact_owner_and_cause_transaction
    fn stage<'a>(
        &'a self,
        session: &'a mut ClientSession,
        publication: NoticePublication<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<()>> {
        Box::pin(async move {
            match publication {
                NoticePublication::SandboxPause {
                    before,
                    after,
                    operation,
                    retained_origin,
                } => {
                    self.stage_publication(
                        session,
                        ResourceObservation {
                            id: before.id.as_str(),
                            owner: before.owner.as_str(),
                            status: before.status.as_str(),
                        },
                        ResourceObservation {
                            id: after.id.as_str(),
                            owner: after.owner.as_str(),
                            status: after.status.as_str(),
                        },
                        PublishedCause::SandboxPause {
                            operation,
                            retained_origin,
                        },
                    )
                    .await?;
                }
                NoticePublication::RuntimeUpdate {
                    before,
                    after,
                    operation,
                    rollback,
                } => {
                    self.stage_publication(
                        session,
                        ResourceObservation {
                            id: before.id.as_str(),
                            owner: before.owner.as_str(),
                            status: before.status.as_str(),
                        },
                        ResourceObservation {
                            id: after.id.as_str(),
                            owner: after.owner.as_str(),
                            status: after.status.as_str(),
                        },
                        PublishedCause::RuntimeUpdate {
                            operation,
                            rollback,
                        },
                    )
                    .await?;
                }
                NoticePublication::AgentLogs {
                    before,
                    after,
                    new_entries,
                } => {
                    let changes = new_entries
                        .iter()
                        .map(|entry| match &entry.kind {
                            AgentLogKind::ApprovalRequested { approval_id, .. } => {
                                ApprovalChange::Request(approval_id.as_str())
                            }
                            AgentLogKind::ApprovalResolved { approval_id, .. } => {
                                ApprovalChange::Resolved(approval_id.as_str())
                            }
                            AgentLogKind::TurnStarted { .. }
                            | AgentLogKind::TurnCompleted { .. }
                            | AgentLogKind::TurnFailed { .. }
                            | AgentLogKind::TurnInterrupted { .. }
                            | AgentLogKind::Stopped { .. }
                            | AgentLogKind::Deleted => ApprovalChange::Reset,
                            _ => ApprovalChange::Other,
                        })
                        .collect::<Vec<_>>();
                    for (approval_id, index) in pending_publication_requests(&changes) {
                        self.stage_publication(
                            session,
                            ResourceObservation {
                                id: before.id.as_str(),
                                owner: before.owner.as_str(),
                                status: before.status.as_str(),
                            },
                            ResourceObservation {
                                id: after.id.as_str(),
                                owner: after.owner.as_str(),
                                status: after.status.as_str(),
                            },
                            PublishedCause::PendingApproval {
                                agent: new_entries[index].agent_id.as_str(),
                                request: approval_id,
                            },
                        )
                        .await?;
                    }
                }
            }
            Ok(())
        })
    }
}
