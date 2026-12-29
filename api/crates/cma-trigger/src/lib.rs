//! Trigger Launch execution and admission services.
#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[cfg(test)]
extern crate self as cma_trigger;

#[cfg(not(verus_keep_ghost))]
pub mod discovery;
#[cfg(not(verus_keep_ghost))]
mod domain;
#[cfg(not(verus_keep_ghost))]
mod policy;
pub mod rules;
#[cfg(not(verus_keep_ghost))]
mod worker;

#[cfg(not(verus_keep_ghost))]
pub use domain::{
    CreateOrResumeLaunch, CreateServiceConnection, LaunchCreateResult, LaunchPolicy,
    LaunchPolicySource, LaunchService, ServiceConnectionService, ServiceConnectionServiceError,
    StartLaunch, TriggerService, TriggerStatistics,
};
#[cfg(not(verus_keep_ghost))]
pub use policy::LiveLaunchPolicy;
#[cfg(not(verus_keep_ghost))]
pub use worker::{
    LaunchProfileStore, LaunchResourceDriver, LaunchResourceEffect, LaunchResourceError,
    LaunchResourceStore, LaunchWorker, LaunchWorkerConfig, LaunchWorkerError,
    ServiceLaunchResourceDependencies, ServiceLaunchResourceDriver,
};

#[cfg(test)]
mod worker_tests;
