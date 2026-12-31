//! Trigger Launch execution and admission services.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
extern crate self as cma_trigger;

pub mod admitted_agent_readback;
pub mod admitted_agent_readback_rules;
pub mod agent_admission_protocol;
pub mod agent_admission_protocol_rules;
pub mod agent_access_update;
pub mod agent_access_update_rules;
pub mod authority;
pub mod discovery;
mod domain;
pub mod guild_shares;
pub mod launch_event_snapshot;
pub mod launch_home_transfer;
pub mod launch_home_transfer_rules;
pub mod launch_publisher_admission;
pub mod launch_publisher_admission_rules;
pub mod launch_store_document_rules;
pub mod launch_store_documents;
pub mod launch_store_due;
pub mod launch_store_event_log;
pub mod launch_store_event_log_rules;
mod launch_store_event_readback;
pub mod launch_store_indexes;
pub mod launch_store_snapshots;
pub mod launch_store_transaction_rules;
pub mod launch_store_transactions;
pub mod launch_store_validation;
pub mod launch_store_validation_rules;
pub mod nyxid;
pub mod pending_home_readiness;
pub mod pending_home_readiness_rules;
mod policy;
pub mod quiet_access_rules;
pub mod rules;
pub mod trigger_definition_document_rules;
pub mod trigger_definition_documents;
pub mod trigger_definition_indexes;
pub mod trigger_publisher_erasure;
pub mod visitor_quota;
pub mod visitor_quota_rules;
pub mod waiting_quiet;
mod worker;

pub use domain::{
    CreateOrResumeLaunch, CreateServiceConnection, LaunchCreateResult, LaunchPolicy,
    LaunchPolicySource, LaunchService, ServiceConnectionService, ServiceConnectionServiceError,
    StartLaunch, TriggerService, TriggerStatistics,
};
pub use policy::LiveLaunchPolicy;
pub use worker::{
    LaunchProfileStore, LaunchResourceDriver, LaunchResourceEffect, LaunchResourceError,
    LaunchResourceStore, LaunchWorker, LaunchWorkerConfig, LaunchWorkerError,
    ServiceLaunchResourceDependencies, ServiceLaunchResourceDriver,
};

#[cfg(test)]
mod worker_tests;
