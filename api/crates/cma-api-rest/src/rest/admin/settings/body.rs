//! Wire models and confidential decoding for platform settings requests.

use axum::{extract::FromRequest, extract::Request, Json};
use layer2_core::profiles::{AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef};
use layer2_core::{
    platform::UsageReportingSettings, AgentProfileId, InactivitySettings, MarketplaceSettings,
    PlatformDefaults, PlatformLimits, PlatformSettings, RetentionSettings, SandboxProfileId,
    TriggerSettings, WorkspaceProfileId,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use utoipa::ToSchema;

use crate::admin_money_failure_rules::{settings_field_index, settings_unknown_guard};
use crate::money_rules::{
    agent_open_patch, patch_presence, patch_value, settings_patch, PatchField, PatchRefusal,
    SettingsPatchPresence,
};

use super::budget::BudgetSettingsBody;
use super::Failure;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfileReferenceBody {
    id: String,
    #[schema(minimum = 1)]
    revision: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlatformDefaultsBody {
    sandbox_profile: ProfileReferenceBody,
    workspace_profile: ProfileReferenceBody,
    agent_profile: ProfileReferenceBody,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct InactivitySettingsBody {
    #[serde(default)]
    auto_pause_enabled: bool,
    #[schema(minimum = 60, maximum = 86400)]
    pause_after_seconds: u64,
    #[serde(default)]
    grace_started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetentionSettingsBody {
    agent_log_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlatformLimitsBody {
    #[schema(minimum = 0, maximum = 65535)]
    max_sandboxes_per_user: u32,
    #[schema(minimum = 0, maximum = 65535)]
    visitor_max_sandboxes: u32,
    visitor_max_launches_per_day: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TriggerSettingsBody {
    enabled: bool,
    orchestration_paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarketplaceSettingsBody {
    enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct UsageReportingSettingsBody {
    measured_visible: bool,
}

impl From<UsageReportingSettingsBody> for UsageReportingSettings {
    fn from(value: UsageReportingSettingsBody) -> Self {
        Self {
            measured_visible: value.measured_visible,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlatformSettingsBody {
    #[serde(default, deserialize_with = "super::budget::present")]
    concurrency: Option<super::ConcurrencyBody>,
    #[serde(default, deserialize_with = "super::budget::present")]
    model_budget: Option<BudgetSettingsBody>,
    #[serde(default)]
    usage_reporting: UsageReportingSettingsBody,
    defaults: PlatformDefaultsBody,
    inactivity: InactivitySettingsBody,
    retention: RetentionSettingsBody,
    limits: PlatformLimitsBody,
    triggers: TriggerSettingsBody,
    marketplace: MarketplaceSettingsBody,
}

impl From<PlatformSettingsBody> for PlatformSettings {
    fn from(value: PlatformSettingsBody) -> Self {
        Self {
            concurrency: value.concurrency.map(Into::into).unwrap_or_default(),
            model_budget: value.model_budget.map(Into::into).unwrap_or_default(),
            usage_reporting: value.usage_reporting.into(),
            defaults: value.defaults.into(),
            inactivity: value.inactivity.into(),
            checkpoints: Default::default(),
            retention: value.retention.into(),
            limits: value.limits.into(),
            triggers: value.triggers.into(),
            marketplace: value.marketplace.into(),
        }
    }
}

impl PlatformSettingsBody {
    // formal: core — Project the exact presence of the submitted concurrency section, Agent-open field, and budget. | money_rules::settings_replacement
    pub(super) fn replacement_plan(&self) -> crate::money_rules::ReplacementPlan {
        crate::money_rules::settings_replacement(
            self.concurrency
                .as_ref()
                .map(|limits| limits.agent_open_concurrency),
            self.model_budget.is_some(),
        )
    }
}

impl From<PlatformSettings> for PlatformSettingsBody {
    fn from(value: PlatformSettings) -> Self {
        Self {
            concurrency: Some(value.concurrency.into()),
            model_budget: Some(value.model_budget.into()),
            usage_reporting: UsageReportingSettingsBody {
                measured_visible: value.usage_reporting.measured_visible,
            },
            defaults: PlatformDefaultsBody {
                sandbox_profile: ProfileReferenceBody {
                    id: value.defaults.sandbox_profile.id.0,
                    revision: value.defaults.sandbox_profile.revision,
                },
                workspace_profile: ProfileReferenceBody {
                    id: value.defaults.workspace_profile.id.0,
                    revision: value.defaults.workspace_profile.revision,
                },
                agent_profile: ProfileReferenceBody {
                    id: value.defaults.agent_profile.id.0,
                    revision: value.defaults.agent_profile.revision,
                },
            },
            inactivity: InactivitySettingsBody {
                auto_pause_enabled: value.inactivity.auto_pause_enabled,
                pause_after_seconds: value.inactivity.pause_after_seconds,
                grace_started_at: value.inactivity.grace_started_at,
            },
            retention: RetentionSettingsBody {
                agent_log_days: value.retention.agent_log_days,
            },
            limits: PlatformLimitsBody {
                max_sandboxes_per_user: value.limits.max_sandboxes_per_user,
                visitor_max_sandboxes: value.limits.visitor_max_sandboxes,
                visitor_max_launches_per_day: value.limits.visitor_max_launches_per_day,
            },
            triggers: TriggerSettingsBody {
                enabled: value.triggers.enabled,
                orchestration_paused: value.triggers.orchestration_paused,
            },
            marketplace: MarketplaceSettingsBody {
                enabled: value.marketplace.enabled,
            },
        }
    }
}

impl From<PlatformDefaultsBody> for PlatformDefaults {
    fn from(value: PlatformDefaultsBody) -> Self {
        Self {
            sandbox_profile: SandboxProfileRef::new(
                SandboxProfileId(value.sandbox_profile.id),
                value.sandbox_profile.revision,
            ),
            workspace_profile: WorkspaceProfileRef::new(
                WorkspaceProfileId(value.workspace_profile.id),
                value.workspace_profile.revision,
            ),
            agent_profile: AgentProfileRef::new(
                AgentProfileId(value.agent_profile.id),
                value.agent_profile.revision,
            ),
        }
    }
}

impl From<InactivitySettingsBody> for InactivitySettings {
    fn from(value: InactivitySettingsBody) -> Self {
        Self {
            auto_pause_enabled: value.auto_pause_enabled,
            pause_after_seconds: value.pause_after_seconds,
            grace_started_at: value.grace_started_at,
        }
    }
}

impl From<RetentionSettingsBody> for RetentionSettings {
    fn from(value: RetentionSettingsBody) -> Self {
        Self {
            checkpoint_grace_days: RetentionSettings::default().checkpoint_grace_days,
            agent_log_days: value.agent_log_days,
        }
    }
}

impl From<PlatformLimitsBody> for PlatformLimits {
    fn from(value: PlatformLimitsBody) -> Self {
        Self {
            max_sandboxes_per_user: value.max_sandboxes_per_user,
            visitor_max_sandboxes: value.visitor_max_sandboxes,
            visitor_max_launches_per_day: value.visitor_max_launches_per_day,
        }
    }
}

impl From<TriggerSettingsBody> for TriggerSettings {
    fn from(value: TriggerSettingsBody) -> Self {
        Self {
            enabled: value.enabled,
            orchestration_paused: value.orchestration_paused,
        }
    }
}

impl From<MarketplaceSettingsBody> for MarketplaceSettings {
    fn from(value: MarketplaceSettingsBody) -> Self {
        Self {
            enabled: value.enabled,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplaceRequest {
    pub(super) expected_revision: u64,
    pub(super) settings: PlatformSettingsBody,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PatchRequest {
    #[serde(default)]
    #[schema(required = false, value_type = super::ConcurrencyBody)]
    concurrency: PatchField<super::ConcurrencyBody>,
    #[serde(default)]
    #[schema(required = false, value_type = BudgetSettingsBody)]
    model_budget: PatchField<BudgetSettingsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = UsageReportingSettingsBody)]
    usage_reporting: PatchField<UsageReportingSettingsBody>,
    pub(super) expected_revision: u64,
    #[serde(default)]
    #[schema(required = false, value_type = PlatformDefaultsBody)]
    defaults: PatchField<PlatformDefaultsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = InactivitySettingsBody)]
    inactivity: PatchField<InactivitySettingsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = RetentionSettingsBody)]
    retention: PatchField<RetentionSettingsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = PlatformLimitsBody)]
    limits: PatchField<PlatformLimitsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = TriggerSettingsBody)]
    triggers: PatchField<TriggerSettingsBody>,
    #[serde(default)]
    #[schema(required = false, value_type = MarketplaceSettingsBody)]
    marketplace: PatchField<MarketplaceSettingsBody>,
}

impl PatchRequest {
    // formal: core — Validate the submitted fields and retain the result for the revision-fenced edit. | money_rules::settings_patch
    pub(super) fn into_edit(
        self,
    ) -> (
        u64,
        impl FnOnce(&PlatformSettings) -> Result<PlatformSettings, Failure>,
    ) {
        let fields = SettingsPatchPresence {
            concurrency: patch_presence(&self.concurrency),
            model_budget: patch_presence(&self.model_budget),
            usage_reporting: patch_presence(&self.usage_reporting),
            defaults: patch_presence(&self.defaults),
            inactivity: patch_presence(&self.inactivity),
            retention: patch_presence(&self.retention),
            limits: patch_presence(&self.limits),
            triggers: patch_presence(&self.triggers),
            marketplace: patch_presence(&self.marketplace),
        };
        let validation = settings_patch(fields);
        // Surface a validation refusal only after the service admits the revision.
        (self.expected_revision, move |current| match validation {
            Ok(()) => Ok(self.apply(current.clone())),
            Err(PatchRefusal::Null(path)) => {
                Err(Failure::Invalid(Some((path.into(), path.into()))))
            }
            Err(PatchRefusal::Empty) => Err(Failure::Invalid(None)),
        })
    }

    // formal: core — Apply the admitted patch and retain the exact omitted Agent-open value. | money_rules::agent_open_patch
    fn apply(mut self, mut settings: PlatformSettings) -> PlatformSettings {
        if let PatchField::Value(limits) = &mut self.concurrency {
            limits.agent_open_concurrency = Some(agent_open_patch(
                limits.agent_open_concurrency,
                settings.concurrency.agent_open_concurrency,
            ));
        }
        apply(self.concurrency, &mut settings.concurrency);
        apply(self.model_budget, &mut settings.model_budget);
        apply(self.usage_reporting, &mut settings.usage_reporting);
        apply(self.defaults, &mut settings.defaults);
        apply(self.inactivity, &mut settings.inactivity);
        apply(self.retention, &mut settings.retention);
        apply(self.limits, &mut settings.limits);
        apply(self.triggers, &mut settings.triggers);
        apply(self.marketplace, &mut settings.marketplace);
        settings
    }
}

// formal: core — Assign the exact supplied field selected by the patch rule. | money_rules::patch_value
fn apply<T: Into<U>, U>(field: PatchField<T>, target: &mut U) {
    if let Some(value) = patch_value(field) {
        *target = value.into();
    }
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResetRequest {
    pub(super) expected_revision: u64,
}

struct FieldSpec {
    name: &'static str,
    children: &'static [FieldSpec],
}

const REF: &[FieldSpec] = &[leaf("id"), leaf("revision")];
const DEFAULTS: &[FieldSpec] = &[
    branch("sandbox_profile", REF),
    branch("workspace_profile", REF),
    branch("agent_profile", REF),
];
const INACTIVITY: &[FieldSpec] = &[
    leaf("auto_pause_enabled"),
    leaf("pause_after_seconds"),
    leaf("grace_started_at"),
];
const RETENTION: &[FieldSpec] = &[leaf("agent_log_days")];
const LIMITS: &[FieldSpec] = &[
    leaf("max_sandboxes_per_user"),
    leaf("visitor_max_sandboxes"),
    leaf("visitor_max_launches_per_day"),
];
const TRIGGERS: &[FieldSpec] = &[leaf("enabled"), leaf("orchestration_paused")];
const MARKETPLACE: &[FieldSpec] = &[leaf("enabled")];
const USAGE_REPORTING: &[FieldSpec] = &[leaf("measured_visible")];
const MODEL_BUDGET: &[FieldSpec] = &[
    leaf("request_models"),
    leaf("enabled"),
    leaf("platform"),
    leaf("owners"),
    leaf("default_policy"),
];
const CONCURRENCY: &[FieldSpec] = &[
    leaf("ordinary_relay_requests"),
    leaf("file_preview_concurrency"),
    leaf("agent_open_concurrency"),
];
const PLATFORM: &[FieldSpec] = &[
    branch("concurrency", CONCURRENCY),
    branch("model_budget", MODEL_BUDGET),
    branch("usage_reporting", USAGE_REPORTING),
    branch("defaults", DEFAULTS),
    branch("inactivity", INACTIVITY),
    branch("retention", RETENTION),
    branch("limits", LIMITS),
    branch("triggers", TRIGGERS),
    branch("marketplace", MARKETPLACE),
];
const REPLACE: &[FieldSpec] = &[leaf("expected_revision"), branch("settings", PLATFORM)];
const PATCH: &[FieldSpec] = &[
    branch("concurrency", CONCURRENCY),
    branch("model_budget", MODEL_BUDGET),
    branch("usage_reporting", USAGE_REPORTING),
    leaf("expected_revision"),
    branch("defaults", DEFAULTS),
    branch("inactivity", INACTIVITY),
    branch("retention", RETENTION),
    branch("limits", LIMITS),
    branch("triggers", TRIGGERS),
    branch("marketplace", MARKETPLACE),
];
const RESET: &[FieldSpec] = &[leaf("expected_revision")];

const fn leaf(name: &'static str) -> FieldSpec {
    FieldSpec {
        name,
        children: &[],
    }
}

const fn branch(name: &'static str, children: &'static [FieldSpec]) -> FieldSpec {
    FieldSpec { name, children }
}

// formal: core — Match the original field spelling to the schema and preserve the first unknown field path. | admin_money_failure_rules::settings_field_index
fn unknown(
    value: &serde_json::Value,
    prefix: &str,
    specs: &[FieldSpec],
) -> Option<(String, String)> {
    let object = value.as_object()?;
    let names: Vec<_> = specs.iter().map(|spec| spec.name).collect();
    for (name, child) in object {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let Some(index) = settings_field_index(name, &names) else {
            return Some((name.clone(), path));
        };
        let spec = &specs[index];
        if !spec.children.is_empty() {
            if let Some(found) = unknown(child, &path, spec.children) {
                return Some(found);
            }
        }
    }
    None
}

trait SettingsRequest: DeserializeOwned {
    const FIELDS: &'static [FieldSpec];
}

impl SettingsRequest for ReplaceRequest {
    const FIELDS: &'static [FieldSpec] = REPLACE;
}
impl SettingsRequest for PatchRequest {
    const FIELDS: &'static [FieldSpec] = PATCH;
}
impl SettingsRequest for ResetRequest {
    const FIELDS: &'static [FieldSpec] = RESET;
}

pub(crate) struct SettingsJson<T>(pub(crate) T);

impl<S, T> FromRequest<S> for SettingsJson<T>
where
    S: Send + Sync,
    T: SettingsRequest,
{
    type Rejection = Failure;

    // formal: core — Preserve JSON decoder refusal, then the first unknown field, then typed form admission. | admin_money_failure_rules::settings_unknown_guard
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<serde_json::Value>::from_request(request, state)
            .await
            .map_err(Failure::body)?;
        settings_unknown_guard(unknown(&value, "", T::FIELDS))
            .map_err(|field| Failure::Invalid(Some(field)))?;
        serde_json::from_value(value)
            .map(Self)
            .map_err(|_| Failure::Invalid(None))
    }
}
