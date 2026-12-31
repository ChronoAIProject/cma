//! The explicit manifest registry is also the migrator's reader floor.
use super::{
    account_notices, activity_audit_index, activity_indexes, activity_page_index,
    agent_log_active_proofs, agent_log_segments, agent_log_source_keys, agent_owner_index,
    binding_collections, binding_indexes, collection_indexes, command_cohort_index,
    command_review_index, credit_standing, guild_events, guild_launch, guild_launch_marks,
    guild_registrations, guild_runs, guild_shares, legacy_answer_proofs, measured_batches,
    measured_custody, measured_index, opening_index, runtime_switches, sandbox_usage_capture,
    turn_policy_index, usage_projections, Result,
};
use mongodb::bson::{doc, Document};

use crate::store::schema::floor_indexes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Activity,
    ActivityPage,
    ActivityAudit,
    LedgerCollection,
    AgentOpening,
    AgentOwnerPage,
    TurnPolicyDue,
    AgentLogSegments,
    AgentLogSourceKeys,
    AgentLogActiveProofs,
    LegacyAnswerProofs,
    GuildShares,
    GuildLaunch,
    GuildLaunchMarks,
    AccountNotices,
    CreditStanding,
    GuildEvents,
    GuildRegistrations,
    GuildRuns,
    BindingCollections,
    BindingIndexes,
    CommandCohort,
    CommandReview,
    SandboxUsageCapture,
    PlatformRuntimeSwitches,
    MeasuredCustody,
    UsageProjections,
    MeasuredBatches,
    MeasuredIndex,
    StartupFloorIndexes,
}

impl Step {
    pub(super) const ALL: [Self; 30] = [
        Self::AgentLogActiveProofs,
        Self::LegacyAnswerProofs,
        Self::GuildShares,
        Self::GuildLaunch,
        Self::GuildLaunchMarks,
        Self::AccountNotices,
        Self::CreditStanding,
        Self::GuildEvents,
        Self::GuildRegistrations,
        Self::GuildRuns,
        Self::MeasuredIndex,
        Self::MeasuredBatches,
        Self::MeasuredCustody,
        Self::SandboxUsageCapture,
        Self::PlatformRuntimeSwitches,
        Self::Activity,
        Self::ActivityPage,
        Self::ActivityAudit,
        Self::LedgerCollection,
        Self::AgentOpening,
        Self::AgentOwnerPage,
        Self::TurnPolicyDue,
        Self::AgentLogSegments,
        Self::AgentLogSourceKeys,
        Self::BindingCollections,
        Self::BindingIndexes,
        Self::CommandCohort,
        Self::CommandReview,
        Self::UsageProjections,
        Self::StartupFloorIndexes,
    ];
    pub(super) fn parse(id: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|step| step.id() == id)
            .ok_or("unknown migration step")
    }
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::StartupFloorIndexes => floor_indexes::MIGRATION,
            Self::CommandCohort => command_cohort_index::ID,
            Self::CommandReview => command_review_index::ID,
            Self::MeasuredCustody => measured_custody::ID,
            Self::UsageProjections => usage_projections::ID,
            Self::MeasuredBatches => measured_batches::ID,
            Self::MeasuredIndex => measured_index::ID,
            Self::SandboxUsageCapture => sandbox_usage_capture::ID,
            Self::PlatformRuntimeSwitches => runtime_switches::ID,
            Self::BindingCollections => binding_collections::ID,
            Self::BindingIndexes => binding_indexes::ID,
            Self::Activity => activity_indexes::ID,
            Self::ActivityPage => activity_page_index::ID,
            Self::ActivityAudit => activity_audit_index::ID,
            Self::LedgerCollection => collection_indexes::ID,
            Self::AgentOpening => opening_index::ID,
            Self::AgentOwnerPage => agent_owner_index::ID,
            Self::TurnPolicyDue => turn_policy_index::ID,
            Self::AgentLogSegments => agent_log_segments::ID,
            Self::AgentLogSourceKeys => agent_log_source_keys::ID,
            Self::AgentLogActiveProofs => agent_log_active_proofs::ID,
            Self::LegacyAnswerProofs => legacy_answer_proofs::ID,
            Self::GuildShares => guild_shares::ID,
            Self::GuildLaunch => guild_launch::ID,
            Self::GuildLaunchMarks => guild_launch_marks::ID,
            Self::AccountNotices => account_notices::ID,
            Self::CreditStanding => credit_standing::ID,
            Self::GuildEvents => guild_events::ID,
            Self::GuildRegistrations => guild_registrations::ID,
            Self::GuildRuns => guild_runs::ID,
        }
    }
    pub(super) fn checksum(self) -> String {
        match self {
            Self::StartupFloorIndexes => floor_indexes::checksum(),
            Self::CommandCohort => command_cohort_index::checksum(),
            Self::CommandReview => command_review_index::checksum(),
            Self::MeasuredCustody => measured_custody::checksum(),
            Self::UsageProjections => usage_projections::checksum(),
            Self::MeasuredBatches => measured_batches::checksum(),
            Self::MeasuredIndex => measured_index::checksum(),
            Self::SandboxUsageCapture => sandbox_usage_capture::checksum(),
            Self::PlatformRuntimeSwitches => runtime_switches::checksum(),
            Self::BindingCollections => binding_collections::checksum(),
            Self::BindingIndexes => binding_indexes::checksum(),
            Self::Activity => activity_indexes::checksum(),
            Self::ActivityPage => activity_page_index::checksum(),
            Self::ActivityAudit => activity_audit_index::checksum(),
            Self::LedgerCollection => collection_indexes::checksum(),
            Self::AgentOpening => opening_index::checksum(),
            Self::AgentOwnerPage => agent_owner_index::checksum(),
            Self::TurnPolicyDue => turn_policy_index::checksum(),
            Self::AgentLogSegments => agent_log_segments::checksum(),
            Self::AgentLogSourceKeys => agent_log_source_keys::checksum(),
            Self::AgentLogActiveProofs => agent_log_active_proofs::checksum(),
            Self::LegacyAnswerProofs => legacy_answer_proofs::checksum(),
            Self::GuildShares => guild_shares::checksum(),
            Self::GuildLaunch => guild_launch::checksum(),
            Self::GuildLaunchMarks => guild_launch_marks::checksum(),
            Self::AccountNotices => account_notices::checksum(),
            Self::CreditStanding => credit_standing::checksum(),
            Self::GuildEvents => guild_events::checksum(),
            Self::GuildRegistrations => guild_registrations::checksum(),
            Self::GuildRuns => guild_runs::checksum(),
        }
    }
    pub(super) fn manifest(self) -> String {
        format!("manifest:{}", self.id())
    }
    pub(super) fn effects(self) -> &'static str {
        match self {
            Self::UsageProjections => "add a projection collection and indexes",
            Self::GuildShares => "add the Guild share collection, one unique and one query index",
            Self::GuildLaunch => {
                "add three Guild launch collections with unique, query and expiry indexes"
            }
            Self::GuildLaunchMarks => {
                "add the Guild launch mark collection, one query and one expiry index"
            }
            Self::AccountNotices => {
                "add the account disable notice collection, two query indexes and one expiry index"
            }
            Self::CreditStanding => {
                "add the account credit standing collection and three query indexes"
            }
            Self::GuildEvents => "add the Guild event collection and one expiry index",
            Self::GuildRegistrations => {
                "add the Guild registration collection, one query index and one expiry index"
            }
            Self::GuildRuns => {
                "add the Guild run collection, two query indexes and one expiry index"
            }
            _ => "add nonunique query indexes only",
        }
    }

    pub(super) fn max_changes(self) -> i64 {
        match self {
            Self::StartupFloorIndexes => 5,
            Self::CommandCohort | Self::CommandReview => 1,
            Self::MeasuredCustody
            | Self::MeasuredBatches
            | Self::AgentLogActiveProofs
            | Self::LegacyAnswerProofs => 1,
            Self::MeasuredIndex => 5,
            Self::UsageProjections => usage_projections::INDEX_COUNT,
            Self::GuildShares => guild_shares::INDEX_COUNT,
            Self::GuildLaunch => guild_launch::INDEX_COUNT,
            Self::GuildLaunchMarks => guild_launch_marks::INDEX_COUNT,
            Self::AccountNotices => account_notices::INDEX_COUNT,
            Self::CreditStanding => credit_standing::INDEX_COUNT,
            Self::GuildEvents => guild_events::INDEX_COUNT,
            Self::GuildRegistrations => guild_registrations::INDEX_COUNT,
            Self::GuildRuns => guild_runs::INDEX_COUNT,
            Self::SandboxUsageCapture => crate::store::sandbox_usage_export::schema::MAX_STEPS,
            Self::PlatformRuntimeSwitches => runtime_switches::MAX_STEPS,
            Self::BindingCollections => self.collections().len() as i64,
            Self::BindingIndexes => 11,
            Self::Activity => 2,
            Self::ActivityPage | Self::ActivityAudit => 1,
            Self::LedgerCollection => 5,
            Self::AgentOpening
            | Self::AgentOwnerPage
            | Self::AgentLogSourceKeys
            | Self::TurnPolicyDue => 1,
            Self::AgentLogSegments => agent_log_segments::MAX_SCHEMA_STEPS,
        }
    }
    pub(super) fn collections(self) -> &'static [&'static str] {
        match self {
            Self::StartupFloorIndexes => &floor_indexes::COLLECTIONS,
            Self::MeasuredCustody => &[measured_custody::COLLECTION],
            Self::UsageProjections => &[usage_projections::COLLECTION],
            Self::MeasuredBatches => &[measured_batches::COLLECTION],
            Self::MeasuredIndex => &[
                measured_index::PROJECTIONS,
                measured_index::MANIFESTS,
                measured_index::BATCHES,
            ],
            Self::AgentLogActiveProofs => &[agent_log_active_proofs::COLLECTION],
            Self::LegacyAnswerProofs => &[legacy_answer_proofs::COLLECTION],
            Self::GuildShares => &[guild_shares::COLLECTION],
            Self::GuildLaunch => &guild_launch::COLLECTIONS,
            Self::GuildLaunchMarks => &[guild_launch_marks::COLLECTION],
            Self::AccountNotices => &[account_notices::COLLECTION],
            Self::CreditStanding => &[credit_standing::COLLECTION],
            Self::GuildEvents => &[guild_events::COLLECTION],
            Self::GuildRegistrations => &[guild_registrations::COLLECTION],
            Self::GuildRuns => &[guild_runs::COLLECTION],
            Self::SandboxUsageCapture => crate::store::sandbox_usage_export::COLLECTIONS,
            Self::PlatformRuntimeSwitches => crate::store::runtime_switches::schema::COLLECTIONS,
            Self::BindingCollections | Self::BindingIndexes => {
                crate::store::bindings::schema::COLLECTIONS
            }
            Self::Activity | Self::ActivityPage | Self::ActivityAudit => &["activity"],
            Self::LedgerCollection => &collection_indexes::COLLECTIONS,
            Self::AgentOpening => &opening_index::COLLECTIONS,
            Self::CommandCohort | Self::CommandReview => &["agent_commands"],
            Self::AgentOwnerPage | Self::TurnPolicyDue => &["agents"],
            Self::AgentLogSourceKeys => &["agent_log"],
            Self::AgentLogSegments => crate::store::agent_log_segments::COLLECTIONS,
        }
    }
    pub(super) fn effect_field(self) -> &'static str {
        match self {
            Self::BindingCollections => "created_collections",
            Self::AgentLogSegments | Self::SandboxUsageCapture | Self::PlatformRuntimeSwitches => {
                "applied_schema_steps"
            }
            Self::Activity
            | Self::ActivityPage
            | Self::ActivityAudit
            | Self::LedgerCollection
            | Self::AgentOpening
            | Self::AgentOwnerPage
            | Self::TurnPolicyDue
            | Self::AgentLogSourceKeys
            | Self::CommandCohort
            | Self::CommandReview
            | Self::MeasuredCustody
            | Self::UsageProjections
            | Self::MeasuredBatches
            | Self::MeasuredIndex
            | Self::AgentLogActiveProofs
            | Self::LegacyAnswerProofs
            | Self::GuildShares
            | Self::GuildLaunch
            | Self::GuildLaunchMarks
            | Self::AccountNotices
            | Self::CreditStanding
            | Self::GuildEvents
            | Self::GuildRegistrations
            | Self::GuildRuns
            | Self::StartupFloorIndexes
            | Self::BindingIndexes => "created_indexes",
        }
    }
    pub(super) async fn inspect(
        self,
        database: &mongodb::Database,
    ) -> Result<Vec<(&'static str, Document)>> {
        match self {
            Self::StartupFloorIndexes => floor_indexes::inspect(database).await,
            Self::CommandReview => Ok(command_review_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("agent_commands", index))
                .collect()),
            Self::CommandCohort => Ok(command_cohort_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("agent_commands", index))
                .collect()),
            Self::MeasuredCustody => measured_custody::inspect(database).await,
            Self::UsageProjections => usage_projections::inspect(database).await,
            Self::MeasuredBatches => measured_batches::inspect(database).await,
            Self::MeasuredIndex => measured_index::inspect(database).await,
            Self::AgentLogActiveProofs => agent_log_active_proofs::inspect(database).await,
            Self::LegacyAnswerProofs => legacy_answer_proofs::inspect(database).await,
            Self::GuildShares => guild_shares::inspect(database).await,
            Self::GuildLaunch => guild_launch::inspect(database).await,
            Self::GuildLaunchMarks => guild_launch_marks::inspect(database).await,
            Self::AccountNotices => account_notices::inspect(database).await,
            Self::CreditStanding => credit_standing::inspect(database).await,
            Self::GuildEvents => guild_events::inspect(database).await,
            Self::GuildRegistrations => guild_registrations::inspect(database).await,
            Self::GuildRuns => guild_runs::inspect(database).await,
            Self::BindingCollections
            | Self::SandboxUsageCapture
            | Self::PlatformRuntimeSwitches => Err("migration requires schema-unit inspection"),
            Self::BindingIndexes => binding_indexes::inspect(database).await,
            Self::Activity => Ok(activity_indexes::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("activity", index))
                .collect()),
            Self::ActivityPage => Ok(activity_page_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("activity", index))
                .collect()),
            Self::ActivityAudit => Ok(activity_audit_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("activity", index))
                .collect()),
            Self::LedgerCollection => collection_indexes::inspect(database).await,
            Self::AgentOpening => opening_index::inspect(database).await,
            Self::TurnPolicyDue => Ok(turn_policy_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("agents", index))
                .collect()),
            Self::AgentOwnerPage => Ok(agent_owner_index::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("agents", index))
                .collect()),
            Self::AgentLogSourceKeys => Ok(agent_log_source_keys::inspect(database)
                .await?
                .into_iter()
                .map(|index| ("agent_log", index))
                .collect()),
            Self::AgentLogSegments => Err("segment migration requires schema-unit inspection"),
        }
    }
    pub(super) async fn create(
        self,
        database: &mongodb::Database,
        collection: &str,
        index: Document,
    ) -> Result<bool> {
        match self {
            Self::StartupFloorIndexes => floor_indexes::create(database, collection, index).await,
            Self::CommandReview if collection == "agent_commands" => {
                command_review_index::create(database, index).await
            }
            Self::CommandCohort if collection == "agent_commands" => {
                command_cohort_index::create(database, index).await
            }
            Self::MeasuredIndex => measured_index::create(database, collection, index).await,
            Self::MeasuredBatches if collection == measured_batches::COLLECTION => {
                measured_batches::create(database, index).await
            }
            Self::AgentLogActiveProofs if collection == agent_log_active_proofs::COLLECTION => {
                agent_log_active_proofs::create(database, index).await
            }
            Self::LegacyAnswerProofs if collection == legacy_answer_proofs::COLLECTION => {
                legacy_answer_proofs::create(database, index).await
            }
            Self::GuildShares if collection == guild_shares::COLLECTION => {
                guild_shares::create(database, index).await
            }
            Self::GuildLaunch => guild_launch::create(database, collection, index).await,
            Self::GuildLaunchMarks if collection == guild_launch_marks::COLLECTION => {
                guild_launch_marks::create(database, index).await
            }
            Self::AccountNotices if collection == account_notices::COLLECTION => {
                account_notices::create(database, index).await
            }
            Self::CreditStanding if collection == credit_standing::COLLECTION => {
                credit_standing::create(database, index).await
            }
            Self::GuildEvents if collection == guild_events::COLLECTION => {
                guild_events::create(database, index).await
            }
            Self::GuildRegistrations if collection == guild_registrations::COLLECTION => {
                guild_registrations::create(database, index).await
            }
            Self::GuildRuns if collection == guild_runs::COLLECTION => {
                guild_runs::create(database, index).await
            }
            Self::MeasuredCustody if collection == measured_custody::COLLECTION => {
                measured_custody::create(database, index).await
            }
            Self::UsageProjections if collection == usage_projections::COLLECTION => {
                usage_projections::create(database, index).await
            }
            Self::BindingIndexes => binding_indexes::create(database, collection, index).await,
            Self::Activity if collection == "activity" => {
                activity_indexes::create(database, index).await
            }
            Self::ActivityPage if collection == "activity" => {
                activity_page_index::create(database, index).await
            }
            Self::ActivityAudit if collection == "activity" => {
                activity_audit_index::create(database, index).await
            }
            Self::LedgerCollection => collection_indexes::create(database, collection, index).await,
            Self::AgentOpening => opening_index::create(database, collection, index).await,
            Self::TurnPolicyDue if collection == "agents" => {
                turn_policy_index::create(database, index).await
            }
            Self::AgentOwnerPage if collection == "agents" => {
                agent_owner_index::create(database, index).await
            }
            Self::AgentLogSourceKeys if collection == "agent_log" => {
                agent_log_source_keys::create(database, index).await
            }
            _ => Err("migration collection mismatch"),
        }
    }
}

pub(super) fn unsupported() -> Document {
    let allowed: Vec<_> = Step::ALL.into_iter().flat_map(|step| [
        doc! {"kind":"manifest","_id":step.manifest(),"migration":step.id(),"checksum":step.checksum()},
        doc! {"kind":"attempt","migration":step.id(),"checksum":step.checksum()},
        doc! {"kind":"index_abort","_id":"destructive_ddl","migration":step.id(),"checksum":step.checksum()},
    ]).chain([doc! {"kind":"lease","_id":"runner"}]).collect();
    doc! {"$or":[
        {"schema":{"$ne":1_i64}}, {"schema":{"$not":{"$type":["int","long"]}}},
        {"schema":{"$type":"array"}}, {"kind":{"$not":{"$type":"string"}}},
        {"kind":{"$type":"array"}}, {"$nor":allowed}
    ]}
}
