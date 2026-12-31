use std::sync::Mutex;

use cma_runtime_wire::home_volume::HomeVolumeMode::{self, *};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_status::RuntimeStatus;
use cma_sandbox_adapter::context_policy::retained_context_tool_binding;
use cma_sandbox_adapter::hosted_context::{inspect_context, refresh_home};
use cma_sandbox_contract::runtime::{RuntimeInspection, RuntimeLifecycle, RuntimeObservation};

fn observation(handle: &str) -> RuntimeObservation<RuntimeHandle> {
    RuntimeObservation {
        sandbox_id: "sandbox".into(),
        generation: 7,
        handle: RuntimeHandle::new(handle),
        image_sha256: "a".repeat(43),
        spec_fingerprint: "b".repeat(43),
        runtime_contract: "4".into(),
        lifecycle: RuntimeLifecycle {
            state: "running".into(),
            reason: None,
        },
    }
}

fn status() -> RuntimeStatus {
    serde_json::from_value(serde_json::json!({
        "sandbox_id": "sandbox", "generation": 7, "home_identity": "a".repeat(43),
        "boot_id": "b".repeat(32), "installation_ready": true, "credential_ready": true,
        "restore_pending": false, "agent_processes": 0
    }))
    .unwrap()
}

#[derive(Default)]
struct Fixture {
    calls: Mutex<Vec<&'static str>>,
    native_result: Option<Result<RuntimeInspection<RuntimeHandle, RuntimeStatus>, &'static str>>,
    adopt: bool,
    consolidated: bool,
}

impl Fixture {
    async fn inspect(
        &self,
        mode: Option<HomeVolumeMode>,
    ) -> Result<Option<RuntimeInspection<RuntimeHandle, RuntimeStatus>>, &'static str> {
        let home = "original-home";
        inspect_context(
            self,
            mode.map(|mode| (&home, mode)),
            |fixture, home| {
                Box::pin(async move {
                    assert_eq!(*home, "original-home");
                    fixture.calls.lock().unwrap().push("observe");
                    let reply = fixture.native_result.clone().transpose()?;
                    Ok(("prepared", reply))
                })
            },
            |fixture, home, prepared, reply| {
                Box::pin(async move {
                    assert_eq!((*home, prepared), ("original-home", "prepared"));
                    fixture.calls.lock().unwrap().push("finish");
                    Ok(reply)
                })
            },
            |fixture| fixture.consolidated,
            |fixture, prepared| {
                Box::pin(async move {
                    assert_eq!(prepared, "prepared");
                    fixture.calls.lock().unwrap().push("consolidated");
                    Ok(None)
                })
            },
            |fixture| {
                Box::pin(async move {
                    fixture.calls.lock().unwrap().push("adopt");
                    Ok(fixture.adopt.then(|| observation("ordinary")))
                })
            },
            |fixture| {
                Box::pin(async move {
                    fixture.calls.lock().unwrap().push("status");
                    Ok(status())
                })
            },
        )
        .await
    }
}

#[tokio::test]
async fn native_and_refresh_choose_the_original_home_layout() {
    for (mode, native, refresh) in [
        (None, false, false),
        (Some(LegacySnapshot), false, false),
        (Some(NativeVctEmptyV1), true, false),
        (Some(NativeVctFullHomeV2), true, true),
    ] {
        assert_eq!(
            refresh_home(mode.map(|mode| ("original", mode))),
            refresh.then_some("original")
        );
        let fixture = Fixture::default();
        assert_eq!(fixture.inspect(mode).await, Ok(None));
        let expected: &[&str] = if native {
            &["observe", "adopt"]
        } else {
            &["adopt"]
        };
        assert_eq!(fixture.calls.lock().unwrap().as_slice(), expected);
    }
}

#[tokio::test]
async fn inspection_preserves_native_admission_and_fallback_order() {
    let exact = RuntimeInspection {
        observation: observation("native"),
        status: Some(status()),
    };
    let fixture = Fixture {
        native_result: Some(Ok(exact.clone())),
        consolidated: true,
        ..Fixture::default()
    };
    assert_eq!(
        fixture.inspect(Some(NativeVctFullHomeV2)).await,
        Ok(Some(exact))
    );
    assert_eq!(*fixture.calls.lock().unwrap(), ["observe", "finish"]);

    let fixture = Fixture {
        native_result: Some(Err("provider refused")),
        consolidated: true,
        ..Fixture::default()
    };
    assert_eq!(
        fixture.inspect(Some(NativeVctFullHomeV2)).await,
        Err("provider refused")
    );
    assert_eq!(*fixture.calls.lock().unwrap(), ["observe"]);

    let fixture = Fixture {
        consolidated: true,
        adopt: true,
        ..Fixture::default()
    };
    assert_eq!(fixture.inspect(Some(NativeVctEmptyV1)).await, Ok(None));
    assert_eq!(*fixture.calls.lock().unwrap(), ["observe", "consolidated"]);

    for (mode, expected_status, expected_calls) in [
        (None, None, vec!["adopt"]),
        (
            Some(LegacySnapshot),
            Some(status()),
            vec!["adopt", "status"],
        ),
        (
            Some(NativeVctEmptyV1),
            Some(status()),
            vec!["observe", "adopt", "status"],
        ),
    ] {
        let fixture = Fixture {
            adopt: true,
            ..Fixture::default()
        };
        assert_eq!(
            fixture.inspect(mode).await,
            Ok(Some(RuntimeInspection {
                observation: observation("ordinary"),
                status: expected_status
            })),
        );
        assert_eq!(*fixture.calls.lock().unwrap(), expected_calls);
    }
}

#[test]
fn retains_only_the_original_complete_tool_binding() {
    assert_eq!(
        retained_context_tool_binding(Some("source"), Some("binding")),
        Some(("source", "binding"))
    );
    assert_eq!(
        retained_context_tool_binding(None, Some("binding")),
        None::<(&str, &str)>
    );
    assert_eq!(
        retained_context_tool_binding(Some("source"), None),
        None::<(&str, &str)>
    );
    assert_eq!(
        retained_context_tool_binding(None, None),
        None::<(&str, &str)>
    );
}
