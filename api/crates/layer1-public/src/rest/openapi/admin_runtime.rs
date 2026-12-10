//! Operator runtime update and pool management contracts.
use crate::rest::admin::{runtime_migration, runtime_update, warm_pools};
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    paths(
        runtime_update::update,
        runtime_migration::migrate,
        runtime_migration::observe,
        warm_pools::list,
        warm_pools::configure,
        warm_pools::resize,
        warm_pools::reconcile,
    ),
    components(schemas(
        warm_pools::WarmPoolList,
        warm_pools::WarmPoolView,
        warm_pools::ConfiguredWarmPool,
        warm_pools::DisabledWarmPool,
        warm_pools::ConfigureWarmPoolBody,
        warm_pools::WarmPoolRuntime,
        warm_pools::ResizeWarmPoolBody,
        warm_pools::ReconcileWarmPoolBody,
    ))
)]
pub(super) struct AdminRuntimeApi;
