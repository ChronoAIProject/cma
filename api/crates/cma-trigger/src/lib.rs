//! Trigger Launch execution and admission services.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
extern crate self as cma_trigger;

pub mod authority;
pub mod connection_routing;
pub mod connection_routing_rules;
pub mod discovery;
mod domain;
pub mod guild_shares;
pub mod inline_image;
pub mod inline_image_rules;
pub mod inline_materializer;
pub mod inline_profile_rules;
pub mod inline_profiles;
pub mod machine_capacity;
pub mod machine_capacity_rules;
pub mod nyxid;
mod policy;
pub mod rules;
pub mod subscription_rules;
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
