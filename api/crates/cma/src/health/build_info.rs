const VERSION: Option<&str> = option_env!("CHRONO_BUILD");
const SOURCE_SHA: Option<&str> = option_env!("CHRONO_BUILD_SHA");

fn compiled_stamp() -> Option<cma_agent_manager::health::BuildInfo> {
    cma_agent_manager::health::BuildInfo::from_stamp(VERSION, SOURCE_SHA)
}

pub(crate) fn print_build_info() -> Result<(), &'static str> {
    let stamp = compiled_stamp().ok_or("Agent Manager has no valid compiled build stamp")?;
    let json = serde_json::to_string(&stamp).map_err(|_| "Could not encode the build stamp")?;
    println!("{json}");
    Ok(())
}

pub(super) fn router() -> axum::Router {
    cma_agent_manager::health::build_info_router(compiled_stamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{header::CACHE_CONTROL, Request, StatusCode},
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    #[tokio::test]
    async fn agent_manager_health_router_serves_the_compiled_build_stamp_without_store_readiness() {
        let (_sender, store) = tokio::sync::watch::channel(None);
        let response = super::super::routes(store, None)
            .oneshot(
                Request::get("/api/v1/build-info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let response = (status, serde_json::from_slice::<Value>(&body).unwrap());
        let expected = match compiled_stamp() {
            Some(_) => (
                StatusCode::OK,
                json!({"version": VERSION, "source_sha": SOURCE_SHA}),
            ),
            None => (StatusCode::SERVICE_UNAVAILABLE, Value::Null),
        };
        assert_eq!(response, expected);
    }
}
