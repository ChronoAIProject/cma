use cma_runtime_policy::{Freshness, RuntimeSwitchKey, SnapshotVersion, SourceMode, SwitchValues};
use layer2_core::runtime_switches::{ChangeReceipt, SwitchStatus};
use serde::Serialize;
use serde_json::json;
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

#[derive(Serialize, ToSchema)]
pub(super) struct SettingsView {
    #[schema(value_type = AgentManagerValues)]
    values: SwitchValues,
    #[schema(value_type = Option<RuntimeSwitchOverrides>)]
    overrides: Option<SwitchValues>,
    #[schema(value_type = Option<VersionView>)]
    version: Option<SnapshotVersion>,
    #[schema(value_type = String)]
    source: SourceMode,
    #[schema(value_type = String)]
    freshness: Freshness,
    source_age_ms: Option<u64>,
    editable: bool,
    #[schema(value_type = Vec<Object>)]
    registry: Vec<serde_json::Value>,
}

impl From<SwitchStatus> for SettingsView {
    fn from(status: SwitchStatus) -> Self {
        let policy = status.policy;
        Self {
            values: policy.values().clone(),
            overrides: status.overrides,
            version: policy.version().cloned(),
            source: policy.source(),
            freshness: policy.freshness(),
            source_age_ms: policy.source_age().map(|age| age.as_millis().try_into().unwrap_or(u64::MAX)),
            editable: status.editable,
            registry: RuntimeSwitchKey::ALL.into_iter().map(|key| {
                let spec = key.spec();
                json!({"key": spec.name, "service": spec.owner, "default": spec.default, "description": spec.description, "failure_policy": spec.failure})
            }).collect(),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(super) struct ReceiptView {
    #[schema(value_type = String, format = "uuid")]
    epoch: Uuid,
    #[schema(value_type = String, format = "uuid")]
    operation_id: Uuid,
    #[schema(value_type = VersionView)]
    version: SnapshotVersion,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor: Option<String>,
    committed_at_ms: i64,
    #[schema(value_type = String)]
    reason_code: layer2_core::runtime_switches::ReasonCode,
    issue_number: Option<u32>,
    #[schema(value_type = Vec<Object>)]
    diff: Vec<layer2_core::runtime_switches::BooleanDiff>,
    #[schema(value_type = RuntimeSwitchOverrides)]
    desired: cma_runtime_policy::SwitchValues,
    status: &'static str,
    propagation: &'static str,
}

impl ReceiptView {
    // formal: core — Expose the exact receipt actor only to an authorized audit reader. | admin_access_rules::audit_visible
    pub(super) fn new(receipt: ChangeReceipt, include_actor: bool) -> Self {
        Self {
            epoch: receipt.id.epoch,
            operation_id: receipt.id.operation_id,
            version: receipt.version,
            actor: crate::admin_access_rules::audit_visible(include_actor, receipt.actor.0),
            committed_at_ms: receipt.committed_at_ms,
            reason_code: receipt.reason_code,
            issue_number: receipt.issue_number,
            desired: receipt
                .diff
                .iter()
                .map(|entry| (entry.key, entry.after_effective))
                .collect(),
            diff: receipt.diff,
            status: "saved",
            propagation: "applying",
        }
    }
}

#[allow(dead_code, reason = "OpenAPI models the serialized domain contract")]
#[derive(ToSchema)]
struct VersionView {
    #[schema(value_type = String, format = "uuid")]
    epoch: Uuid,
    #[schema(pattern = "^(0|[1-9][0-9]{0,18})$")]
    revision: String,
    document_schema_version: u16,
    registry_version: u16,
    defaults_hash: String,
}

#[allow(dead_code, reason = "OpenAPI models the serialized domain contract")]
#[derive(ToSchema)]
pub(super) struct ChangeRequest {
    #[schema(value_type = String, format = "uuid")]
    expected_epoch: Uuid,
    #[schema(pattern = "^(0|[1-9][0-9]{0,18})$")]
    expected_revision: String,
    #[schema(value_type = String, format = "uuid")]
    operation_id: Uuid,
    #[schema(value_type = RuntimeSwitchOverrides)]
    set: serde_json::Value,
    reset_keys: Vec<String>,
    reason_code: String,
    issue_number: Option<u32>,
}

#[allow(dead_code, reason = "OpenAPI models the serialized domain contract")]
#[derive(ToSchema)]
pub(super) struct GatewayProjection {
    version: VersionView,
    scope: String,
    #[schema(value_type = RuntimeSwitchGatewayValues)]
    values: serde_json::Value,
    digest: String,
    source_age_ms: u64,
    stale: bool,
}

#[derive(OpenApi)]
#[openapi(
    paths(
        super::read,
        super::change,
        super::receipt,
        super::history,
        super::projection
    ),
    components(schemas(
        SettingsView,
        ReceiptView,
        VersionView,
        ChangeRequest,
        GatewayProjection,
        RuntimeSwitchOverrides,
        AgentManagerValues,
        RuntimeSwitchGatewayValues
    ))
)]
struct RuntimeSwitchApi;

struct RuntimeSwitchOverrides;
struct AgentManagerValues;
struct RuntimeSwitchGatewayValues;

macro_rules! values_schema {
    ($name:ident, $scope:ident, $required:literal) => {
        impl utoipa::ToSchema for $name {}
        impl utoipa::PartialSchema for $name {
            fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
                use cma_runtime_policy::{RegistryV1, Scope};
                use utoipa::openapi::{schema::AdditionalProperties, ObjectBuilder, Type};

                let mut object = ObjectBuilder::new()
                    .additional_properties(Some(AdditionalProperties::FreeForm(false)));
                for key in RegistryV1::keys(Scope::$scope) {
                    let spec = key.spec();
                    object = object.property(
                        spec.name,
                        ObjectBuilder::new()
                            .schema_type(Type::Boolean)
                            .description(Some(spec.description)),
                    );
                    if $required {
                        object = object.required(spec.name);
                    }
                }
                object.build().into()
            }
        }
    };
}

values_schema!(RuntimeSwitchOverrides, AgentManager, false);
values_schema!(AgentManagerValues, AgentManager, true);
values_schema!(RuntimeSwitchGatewayValues, EventGateway, true);

pub(in crate::rest) fn document() -> utoipa::openapi::OpenApi {
    RuntimeSwitchApi::openapi()
}
