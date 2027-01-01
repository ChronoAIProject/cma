//! Deployment configuration retained across the resource-model rebuild.
//!
//! Process transport, authentication, durable infrastructure and protection.

use std::{collections::BTreeSet, net::SocketAddr, time::Duration};

use axum::http::HeaderValue;
use ipnet::IpNet;
use layer2_core::ServiceId;

use crate::{auth::AuthMode, store::AuthEncryptionKey};

pub(crate) use access_origins::retained as parse_agent_access_retained_origins;
use cma_agent_manager::config::{access_migration, access_origins};
mod access_snapshot;
use cma_agent_manager::config::account_deletion;
use cma_agent_manager::config::activity;
use cma_agent_manager::config::lifecycle_failure;
use cma_agent_manager::config::startup_schema;
pub(crate) use startup_schema::StartupSchemaMode;
mod control_admission;
mod creation_outcomes;
use cma_agent_manager::config::admission_log;
use cma_agent_manager::config::legal_terms;
pub(crate) use control_admission::ControlAdmissionConfig;
pub(crate) use creation_outcomes::CreationOutcomesConfig;
mod auth_mode;
mod debug;
use cma_agent_manager::config::global_admission;
mod guild;
mod guild_launch;
pub(crate) mod guild_runtime;
pub(crate) mod guild_service;
use cma_agent_manager::config::http_connections;
pub(crate) mod identity_events;
pub(crate) use access_migration::{parse as parse_agent_access_migration, AgentAccessMigration};
use cma_agent_manager::config::provider_tool_relay;
use cma_agent_manager::config::public_owner_sandbox_limit;
#[cfg(test)]
pub(crate) use cma_agent_manager::config::AnonymousPublicConfig;
pub(crate) use provider_tool_relay::ProviderToolRelay;
mod agent_sandbox;
pub(crate) use cma_agent_manager::config::agent_manager::AgentManagerReplicas;
use cma_agent_manager::config::execution;
use cma_agent_manager::config::gateway;
mod home;
mod nyxid;
use cma_agent_manager::config::oauth_resource;
mod profiles;
use cma_agent_manager::config::public_streams;
pub use cma_agent_manager::config::RateLimitConfig;
mod inspection_refusal;
pub(crate) use inspection_refusal::InspectionRefusalControl;
mod relay_capacity;
use cma_agent_manager::config::repository_runtime_images;
mod runtime;
use cma_agent_manager::config::staging_sandbox;
mod startup_failure_fixture;
pub(crate) use cma_agent_manager::config::suggestion_control;
pub(crate) use runtime::deployment_id_from_lookup;
pub(crate) use staging_sandbox::StagingSandboxControls;
mod runtime_capacity;
use cma_agent_manager::config::runtime_migration;
mod shell_settings;
pub(crate) use relay_capacity::RelayCapacityConfig;
pub(crate) use shell_settings::{BackendFreeConfig, StartupConfig};

use cma_agent_manager::config::feature_switches;
pub(crate) use cma_agent_manager::config::migration::{migration_flag, migration_lookup};
mod features;
pub(crate) use cma_core_store::task_audit;
use cma_agent_manager::config::bot_father;
use cma_agent_manager::config::browser_session;
use cma_agent_manager::config::task_experience;
pub(crate) use cma_auth::service_config::ServiceAuthorizationConfig;
pub(crate) use features::home_backup::HomeBackupConfig;
pub(crate) use features::{FeatureFlags, ManagedMachineUpdates};
pub(crate) use gateway::GatewayConfig;
mod documents;
pub(crate) mod report_views;
use cma_agent_manager::config::sandbox_billing;
mod sandbox_usage_export;
pub(crate) use sandbox_usage_export::UsageCaptureConfig;
pub(crate) mod sandbox_metrics;
use cma_agent_manager::config::usage_billing;
mod usage_transport;
pub(crate) use bot_father::BotFatherConfig;
pub(crate) use documents::{from_lookup as document_storage_config, DocumentStorageConfig};
pub(crate) use profiles::DefaultProfileConfig;
pub(crate) use runtime::{canary as runtime_canary, RuntimeConfig};
pub(crate) use sandbox_billing::SandboxBillingConfig;
pub(crate) use sandbox_metrics::MetricsConfig;
pub(crate) use usage_billing::UsageBillingConfig;
pub(crate) use usage_transport::UsageExportConfig;

// formal: blocked — Require Notification storage when either observed switch is enabled. | FeatureFlags and the Notifications rule | Pass the exact manual and automatic settings to notification_schema_requirement. | config::features::notification_tests::notification_storage_requires_either_enabled_switch
pub(crate) fn notifications_storage_required(features: &FeatureFlags) -> bool {
    let automatic = features.automatic_notifications;
    cma_notifications::rules::notification_schema_requirement(
        features.notifications_enabled,
        Some(automatic),
    )
    .unwrap_or(automatic)
}

const DEFAULT_BIND: &str = "0.0.0.0:8080";
const DEFAULT_PUBLIC_URL: &str = "http://localhost:8080";
const DEFAULT_CORS_ORIGIN: &str = "http://localhost:5173";
const DEFAULT_DATABASE: &str = "chrono_bot";
pub(crate) const MONGO_DIAGNOSTICS_ENABLED: &str = "CHRONO_MONGO_DIAGNOSTICS_ENABLED";
pub(crate) const OBSERVATION_OPEN_TRACE_ENABLED: &str = "CHRONO_OBSERVATION_OPEN_TRACE_ENABLED";
const DEFAULT_ACTIVITY_RETENTION_DAYS: u64 = 90;
pub(crate) const REQUIRED_BASELINE_SERVICES: &[&str] = &["chrono-llm-public", "ornn-api"];
const DEFAULT_BASELINE_SERVICES: &str = "chrono-llm-public,ornn-api";
const DEFAULT_TRUSTED_PROXY_HOPS: usize = 1;
const MAX_TRUSTED_PROXY_HOPS: usize = 16;

/// TCP peers allowed to provide the load balancer's client-address chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedProxyConfig {
    pub cidrs: Vec<IpNet>,
    pub forwarded_hops: usize,
    pub cloudflare_cidrs: Vec<IpNet>,
}

impl TrustedProxyConfig {
    fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        let cidrs = parse_networks(
            "CHRONO_SERVER_TRUSTED_PROXY_CIDRS",
            &value_or(lookup, "CHRONO_SERVER_TRUSTED_PROXY_CIDRS", "")?,
        )?;
        let cloudflare_cidrs = parse_networks(
            "CHRONO_SERVER_CLOUDFLARE_PROXY_CIDRS",
            &value_or(lookup, "CHRONO_SERVER_CLOUDFLARE_PROXY_CIDRS", "")?,
        )?;
        validate_cloudflare_networks(&cidrs, &cloudflare_cidrs)?;
        let forwarded_hops = parse_usize(
            "CHRONO_SERVER_TRUSTED_PROXY_HOPS",
            &value_or(
                lookup,
                "CHRONO_SERVER_TRUSTED_PROXY_HOPS",
                &DEFAULT_TRUSTED_PROXY_HOPS.to_string(),
            )?,
            1,
            MAX_TRUSTED_PROXY_HOPS,
        )?;
        Ok(Self {
            cidrs,
            forwarded_hops,
            cloudflare_cidrs,
        })
    }

    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        Self {
            cidrs: Vec::new(),
            forwarded_hops: DEFAULT_TRUSTED_PROXY_HOPS,
            cloudflare_cidrs: Vec::new(),
        }
    }
}

/// Complete process configuration for the temporary discovery boundary.
#[derive(Clone)]
pub struct Config {
    pub(crate) runtime_policy:
        std::sync::Arc<std::sync::OnceLock<std::sync::Arc<cma_runtime_policy::SnapshotCell>>>,
    pub(crate) runtime_switch_source: cma_runtime_policy::SourceMode,
    pub(crate) runtime_switch_writes: bool,
    pub(crate) creation_outcomes: Option<CreationOutcomesConfig>,
    pub(crate) creation_writer_epoch: Option<String>,
    pub(crate) account_deletion_enabled: bool,
    /// Published terms and privacy notice; `None` records no consent.
    pub(crate) legal_terms: Option<layer2_core::legal_consent::LegalTerms>,
    pub(crate) retain_legal_consents: bool,
    pub(crate) account_erasure_sandbox_claims: bool,
    pub(crate) account_erasure_transaction_drain_seconds: u64,
    pub(crate) global_sandbox_limit: u16,
    pub(crate) public_owner_sandbox_limit: Option<std::num::NonZeroU16>,
    pub(crate) guild: guild::GuildConfig,
    pub(crate) agent_log_fleet_percent: u8,
    pub(crate) bounded_admission_agents: Vec<layer2_core::AgentId>,
    pub bind: SocketAddr,
    pub(crate) http_connection_max_age: Option<std::time::Duration>,
    pub metrics_bind: SocketAddr,
    pub(crate) task_audit: Option<task_audit::Selection>,
    pub public_url: String,
    /// Explicit prior authorities for credentials already installed in live Agents.
    pub agent_access_retained_origins: Vec<String>,
    pub(crate) agent_access_transport_migration: Option<AgentAccessMigration>,
    pub(crate) provider_tool_relay: Option<ProviderToolRelay>,
    pub nyxid_public_url: Option<String>,
    pub nyxid_service_id: Option<String>,
    pub nyxid_oauth_api_resource: Option<String>,
    pub nyxid_proxy_issuer: Option<String>,
    pub nyxid_proxy_jwks_url: Option<String>,
    pub nyxid_proxy_audience: Option<String>,
    pub cors_origins: Vec<HeaderValue>,
    pub rate_limits: RateLimitConfig,
    pub(crate) control_admission: ControlAdmissionConfig,
    pub(crate) public_stream_limit: usize,
    pub(crate) relay_capacity: RelayCapacityConfig,
    pub(crate) observation_open_trace: bool,
    pub(crate) terminal_observation: bool,
    pub trusted_proxies: TrustedProxyConfig,
    pub mongodb_uri: String,
    pub mongodb_database: String,
    pub mongodb_authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
    pub deployment_id: String,
    pub runtime: RuntimeConfig,
    pub(crate) staging_startup_failure:
        Option<layer3_adapter::runtime_bootstrap::StagingStartupFailure>,
    pub execution: layer2_core::sandbox::ProvisioningExecution,
    pub baseline_services: Vec<ServiceId>,
    pub auth_encryption_key: AuthEncryptionKey,
    pub activity_retention: Duration,
    pub(crate) startup_schema_mode: StartupSchemaMode,
    pub lifecycle_failure_metadata_enabled: bool,
    pub activity_async_enabled: bool,
    pub activity_operational_read_sampling_enabled: bool,
    pub activity_ingress_audit_enabled: bool,
    pub activity_gateway_audit_subject: Option<layer2_core::SubjectId>,
    pub default_profiles: DefaultProfileConfig,
    pub agent_manager_sandbox_capacity: layer3_adapter::SandboxCapacity,
    pub desktop_verified_runtime_image: Option<String>,
    pub(crate) desktop_retained_runtime_images: BTreeSet<String>,
    pub(crate) public_repository_verified_runtime_images: BTreeSet<String>,
    pub(crate) public_repository_snapshot_enabled: bool,
    pub auth_mode: AuthMode,
    pub browser_session_join_enabled: bool,
    pub features: FeatureFlags,
    pub(crate) home_backup: HomeBackupConfig,
    pub(crate) service_authorization: Option<ServiceAuthorizationConfig>,
    pub(crate) agent_manager_replicas: Option<AgentManagerReplicas>,
    pub task_experience:
        std::sync::Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>,
    pub gateway: Option<GatewayConfig>,
    pub usage_billing: Option<UsageBillingConfig>,
    pub(crate) usage_capture: Option<UsageCaptureConfig>,
    pub(crate) usage_export: Option<UsageExportConfig>,
    pub(crate) credit_stop_service_id: Option<String>,
    pub(crate) usage_metrics: MetricsConfig,
    pub(crate) usage_measured: bool,
    pub sandbox_billing: Option<SandboxBillingConfig>,
    pub bot_father: Option<BotFatherConfig>,
    pub document_storage: Option<DocumentStorageConfig>,
}

fn parse_verified_images(
    key: &str,
    raw: Option<String>,
    limit: Option<usize>,
) -> Result<BTreeSet<String>, String> {
    let mut images = BTreeSet::new();
    for image in raw
        .as_deref()
        .filter(|value| !value.is_empty())
        .into_iter()
        .flat_map(|value| value.split(','))
    {
        if limit.is_some_and(|max| images.len() >= max) {
            return Err(format!("{key} exceeds the allowed number of images"));
        }
        if !crate::agent_lifecycle::valid_immutable_image(image) || !images.insert(image.to_owned())
        {
            return Err(format!("{key} requires unique immutable image references"));
        }
    }
    Ok(images)
}

impl Config {
    fn with_provider(
        lookup: impl FnMut(&str) -> Result<Option<String>, String>,
        provider: runtime::Provider,
    ) -> Result<Self, String> {
        const RETAINED_DESKTOP: &str = "CHRONO_DESKTOP_RETAINED_RUNTIME_IMAGES";
        const PUBLIC_REPOSITORY: &str = "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES";
        let mut lookup = repository_runtime_images::with_bundle(lookup)?;
        let shell_settings::ServerSettings {
            bind,
            metrics_bind,
            public_url,
            cors_origins,
        } = shell_settings::server(&mut lookup)?;
        let agent_access_retained_origins = access_origins::retained(&mut lookup)?;
        let agent_access_transport_migration = access_migration::parse(&mut lookup)?;
        let provider_tool_relay = provider_tool_relay::parse(&mut lookup, &public_url)?;
        if agent_access_transport_migration
            .as_ref()
            .is_some_and(|migration| {
                migration.origin.trim_end_matches('/') != public_url.trim_end_matches('/')
            })
        {
            return Err("CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION origin must match CHRONO_SERVER_PUBLIC_URL".into());
        }
        let features = FeatureFlags::from_lookup(&mut lookup)?;
        if features.home_backup_expiry_enabled {
            return Err("CHRONO_HOME_BACKUP_EXPIRY_ENABLED requires a qualified deletion provider; retention preparation cannot be enabled".into());
        }
        let home_backup = HomeBackupConfig::from_lookup(&mut lookup, features.home_backup_enabled)?;
        let service_authorization =
            ServiceAuthorizationConfig::from_lookup(&mut lookup, features.service_authorization)?;
        let account_deletion_enabled = account_deletion::enabled(&mut lookup)?;
        let legal_terms = legal_terms::from_lookup(&mut lookup)?;
        let creation_outcomes = CreationOutcomesConfig::from_lookup(&mut lookup)?;
        let creation_writer_epoch = CreationOutcomesConfig::writer_epoch(&mut lookup)?;
        let account_erasure_transaction_drain_seconds =
            account_deletion::transaction_drain(&mut lookup)?;
        let global_sandbox_limit = global_admission::from_lookup(&mut lookup)?;
        let public_owner_sandbox_limit = public_owner_sandbox_limit::from_lookup(&mut lookup)?;
        let guild = guild::from_lookup(&mut lookup, features.guild_shares)?;
        let bounded_admission_agents = admission_log::from_lookup(&mut lookup)?;
        let rate_limits = RateLimitConfig::from_lookup(&mut lookup)?;
        let trusted_proxies = TrustedProxyConfig::from_lookup(&mut lookup)?;
        let shell_settings::DatabaseSettings {
            mongodb_uri,
            mongodb_database,
            mongodb_authority,
            deployment_id,
        } = shell_settings::database(&mut lookup)?;
        let runtime = RuntimeConfig::from_lookup(&mut lookup, provider)?;
        let execution = execution::from_lookup(&mut lookup)?;
        let mut baseline_services = parse_service_ids(
            "CHRONO_BASELINE_SERVICES",
            &value_or(
                &mut lookup,
                "CHRONO_BASELINE_SERVICES",
                DEFAULT_BASELINE_SERVICES,
            )?,
        )?;
        baseline_services.extend(
            REQUIRED_BASELINE_SERVICES
                .iter()
                .map(|id| ServiceId::new(*id)),
        );
        baseline_services.sort();
        baseline_services.dedup();
        let auth_encryption_key =
            AuthEncryptionKey::from_base64(&required(&mut lookup, "CHRONO_AUTH_ENCRYPTION_KEY")?)?;
        let activity_retention = shell_settings::activity_retention(&mut lookup)?;
        let default_profiles = DefaultProfileConfig::from_lookup(&mut lookup)?;
        let agent_manager_sandbox_capacity = profiles::agent_manager_capacity(&mut lookup)?;

        let shell_settings::AuthenticationSettings {
            auth_mode,
            nyxid_public_url,
        } = shell_settings::authentication(&mut lookup, &public_url)?;
        let document_storage = document_storage_config(&mut lookup)?;
        if agent_access_transport_migration.is_some() && document_storage.is_none() {
            return Err(
                "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION requires managed document context".into(),
            );
        }
        let agent_manager_replicas = AgentManagerReplicas::from_lookup(&mut lookup)?;
        if features.agent_shared_observation && agent_manager_replicas.is_none() {
            return Err("CHRONO_AGENT_SHARED_OBSERVATION_ENABLED requires CHRONO_AGENT_MANAGER_REPLICAS_ENABLED".into());
        }
        let runtime_switch_source =
            crate::runtime_policy::source_mode(lookup("CHRONO_RUNTIME_SWITCH_SOURCE")?.as_deref())?;
        let runtime_switch_writes =
            features::flag(&mut lookup, "CHRONO_RUNTIME_SWITCH_WRITES_ENABLED")?;
        Ok(Self {
            runtime_policy: Default::default(),
            runtime_switch_source,
            runtime_switch_writes,
            global_sandbox_limit,
            public_owner_sandbox_limit,
            guild,
            account_deletion_enabled,
            legal_terms,
            creation_outcomes,
            creation_writer_epoch,
            retain_legal_consents: account_deletion::retain_legal_consents(&mut lookup)?,
            account_erasure_sandbox_claims: account_deletion::sandbox_claims(&mut lookup)?,
            account_erasure_transaction_drain_seconds,
            bind,
            http_connection_max_age: http_connections::max_age(&mut lookup)?,
            metrics_bind,
            task_audit: task_audit::Selection::from_lookup(&mut lookup)?,
            public_stream_limit: public_streams::from_lookup(&mut lookup)?,
            relay_capacity: RelayCapacityConfig::from_lookup(&mut lookup)?,
            observation_open_trace: features::flag(&mut lookup, OBSERVATION_OPEN_TRACE_ENABLED)?,
            terminal_observation: features::flag(
                &mut lookup,
                "CHRONO_TERMINAL_OBSERVATION_ENABLED",
            )?,
            public_url,
            agent_access_retained_origins,
            agent_access_transport_migration,
            provider_tool_relay,
            nyxid_public_url,
            nyxid_service_id: lookup("CHRONO_NYXID_SERVICE_ID")?.filter(|id| !id.trim().is_empty()),
            nyxid_oauth_api_resource: oauth_resource::parse(lookup(
                "CHRONO_NYXID_OAUTH_API_RESOURCE",
            )?)?,
            nyxid_proxy_issuer: lookup("CHRONO_NYXID_PROXY_ISSUER")?,
            nyxid_proxy_jwks_url: lookup("CHRONO_NYXID_PROXY_JWKS_URL")?,
            nyxid_proxy_audience: lookup("CHRONO_NYXID_PROXY_AUDIENCE")?,
            cors_origins,
            rate_limits,
            control_admission: ControlAdmissionConfig::from_lookup(&mut lookup)?,
            trusted_proxies,
            mongodb_uri,
            mongodb_database,
            mongodb_authority,
            deployment_id,
            runtime,
            staging_startup_failure: startup_failure_fixture::from_lookup(
                &mut lookup,
                std::time::SystemTime::now(),
            )?,
            execution,
            baseline_services,
            auth_encryption_key,
            activity_retention,
            startup_schema_mode: StartupSchemaMode::from_lookup(&mut lookup)?,
            lifecycle_failure_metadata_enabled: lifecycle_failure::enabled(&mut lookup)?,
            activity_async_enabled: activity::enabled(&mut lookup)?,
            activity_operational_read_sampling_enabled: activity::sampling_enabled(&mut lookup)?,
            activity_ingress_audit_enabled: activity::ingress_audit_enabled(&mut lookup)?,
            activity_gateway_audit_subject: activity::gateway_audit_subject(&mut lookup)?,
            default_profiles,
            agent_manager_sandbox_capacity,
            desktop_verified_runtime_image: lookup("CHRONO_DESKTOP_VERIFIED_RUNTIME_IMAGE")?
                .filter(|value| !value.is_empty()),
            desktop_retained_runtime_images: parse_verified_images(
                RETAINED_DESKTOP,
                lookup(RETAINED_DESKTOP)?,
                Some(4),
            )?,
            public_repository_snapshot_enabled: features::flag(
                &mut lookup,
                "CHRONO_PUBLIC_REPOSITORY_SNAPSHOT_ENABLED",
            )?,
            public_repository_verified_runtime_images: parse_verified_images(
                PUBLIC_REPOSITORY,
                lookup(PUBLIC_REPOSITORY)?,
                None,
            )?,
            auth_mode,
            browser_session_join_enabled: browser_session::from_lookup(&mut lookup)?,
            features,
            home_backup,
            service_authorization,
            agent_manager_replicas,
            task_experience: task_experience::from_lookup(&mut lookup)?,
            bounded_admission_agents,
            // The explicit cohort remains the sole startup opt-in for bounded admission.
            agent_log_fleet_percent: 0,
            gateway: GatewayConfig::from_lookup(&mut lookup)?,
            usage_billing: UsageBillingConfig::from_lookup(&mut lookup)?,
            usage_capture: UsageCaptureConfig::from_lookup(&mut lookup)?,
            usage_export: UsageExportConfig::from_lookup(&mut lookup)?,
            credit_stop_service_id: identity_events::credit_stop_from_lookup(&mut lookup)?,
            usage_metrics: MetricsConfig::from_lookup(&mut lookup)?,
            usage_measured: sandbox_usage_export::measured_enabled(&mut lookup)?,
            sandbox_billing: SandboxBillingConfig::from_lookup(&mut lookup)?,
            bot_father: BotFatherConfig::from_lookup(&mut lookup)?,
            document_storage,
        })
    }
}

use cma_agent_manager::config::config_validation::{
    parse_canonical_https_origin, parse_networks, parse_service_ids, parse_u64, parse_usize,
    required, strict_env, validate_cloudflare_networks, validate_mongodb_uri, validate_origin,
    value_or,
};

#[cfg(test)]
mod interface_feature_tests;
#[cfg(test)]
mod move_contract_tests;
#[cfg(test)]
mod process_config_tests;
#[cfg(test)]
pub(crate) mod test_fixture;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use test_fixture::configured as configured_fixture;
#[cfg(test)]
pub(crate) use tests::{desktop_canary_config, retained_runtime_config};

#[cfg(test)]
mod graduation_tests;
