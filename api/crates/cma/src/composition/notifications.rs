//! Connect the producer's validated transaction records to Notifications.

pub(super) mod routes;


use cma_core_store::notice_publication::{NoticePublication, NoticePublicationSink};
use cma_notifications::{
    store::AutomaticNotifications,
    triggers::{plan_published_notice, PublishedCause, ResourceObservation},
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{AgentLogKind, PendingAgentApprovals};
use mongodb::{ClientSession, Database};

pub(super) struct Publisher {
    notices: AutomaticNotifications,
    database: Database,
}

impl Publisher {
    // formal: core — Verify the notification collection already exists and bind its majority handle. | cma_notifications::rules::notification_schema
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

    // formal: core — Stage the proved publication after serializing its exact owner with Account erasure. | cma_notifications::triggers::plan_published_notice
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
    // formal: core — Pass the guarded post-image and pending approvals from the current publication to the trigger rule. | cma_notifications::triggers::plan_published_notice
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
                    let mut pending = PendingAgentApprovals::default();
                    for entry in new_entries {
                        pending.observe(entry);
                    }
                    for entry in pending.into_entries() {
                        if let AgentLogKind::ApprovalRequested { approval_id, .. } = &entry.kind {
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
                                    agent: entry.agent_id.as_str(),
                                    request: approval_id,
                                },
                            )
                            .await?;
                        }
                    }
                }
            }
            Ok(())
        })
    }
}
