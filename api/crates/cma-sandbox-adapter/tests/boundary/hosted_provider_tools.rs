use std::sync::Mutex;

use cma_runtime_wire::agent::{AgentOpenRequest, PermissionLevel, ReasoningEffort, RuntimeOptions};
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::tool_proxy::{ToolProxyRequest, ToolProxyStatus};
use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};
use cma_sandbox_adapter::hosted_provider_tools::{resolve_provider_tools, ProviderToolRefusal};
use cma_sandbox_adapter::provider_tool_policy::{provider_tool_scope_matches, ProviderToolScope};

fn request() -> AgentOpenRequest {
    AgentOpenRequest::new("tool-open", RuntimeOptions::default(), None)
}

#[test]
fn provider_tool_scope_preserves_all_wire_request_fields() {
    let original = request();
    fn scope(request: &AgentOpenRequest) -> ProviderToolScope<'_> {
        ProviderToolScope {
            runtime: "held-runtime",
            request,
            fence: 7,
            sandbox: "held-sandbox",
            generation: 3,
        }
    }
    for change in [
        (|request| request.operation_id.push('x')) as fn(&mut AgentOpenRequest),
        |request| request.request_sha256.push('x'),
        |request| request.resume_conversation = Some("conversation".to_owned()),
        |request| request.options.model = Some("test-model".to_owned()),
        |request| request.options.reasoning_effort = ReasoningEffort::High,
        |request| request.options.permission = PermissionLevel::Autonomous,
        |request| request.options.own_credential = !request.options.own_credential,
        |request| request.options.isolated_agent = !request.options.isolated_agent,
        |request| request.options.working_directory.push('x'),
        |request| request.options.home_directory.push('x'),
        |request| request.options.slot.0.push('x'),
    ] {
        let mut changed = original.clone();
        change(&mut changed);
        assert_ne!(changed, original);
        assert!(!provider_tool_scope_matches(
            scope(&original),
            scope(&changed)
        ));
    }

    let mut saved = original.clone();
    saved.resume_conversation = Some("conversation".to_owned());
    saved.options.model = Some("test-model".to_owned());
    assert!(provider_tool_scope_matches(
        scope(&saved),
        scope(&saved.clone())
    ));
    let mut changed = saved.clone();
    changed.resume_conversation = Some("another-conversation".to_owned());
    assert!(!provider_tool_scope_matches(scope(&saved), scope(&changed)));
    changed = saved.clone();
    changed.options.model = Some("another-model".to_owned());
    assert!(!provider_tool_scope_matches(scope(&saved), scope(&changed)));
    assert!(provider_tool_scope_matches(
        scope(&original),
        scope(&original.clone())
    ));
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Binding {
    handle: RuntimeHandle,
    request: AgentOpenRequest,
    proxy: ToolProxyRequest,
    observed: Option<ToolProxyStatus>,
}

impl Binding {
    fn scope(&self) -> (&RuntimeHandle, &AgentOpenRequest, u64, &ToolProxyRequest) {
        (&self.handle, &self.request, 7, &self.proxy)
    }
}

#[derive(Clone, Copy)]
enum Reply {
    Exact,
    Other,
    StaleBoot,
}

struct Source<'a> {
    binding: Option<Binding>,
    calls: &'a Mutex<Vec<&'static str>>,
}

#[tokio::test]
async fn tool_resolution_checks_scope_before_exchange() {
    let handle = RuntimeHandle::new("held-runtime");
    let request = request();
    let proxy = ToolProxyRequest {
        sandbox_id: "held-sandbox".into(),
        generation: 3,
        endpoint: "https://gateway.example.test/mcp".into(),
        credential_generation: 2,
    };
    let ready = Binding {
        handle: handle.clone(),
        request: request.clone(),
        proxy: proxy.clone(),
        observed: None,
    };
    let exact_status = ToolProxyStatus {
        request: proxy.clone(),
        boot_id: "b".repeat(32),
    };
    let mut changed = ready.clone();
    changed.request.options.isolated_agent = true;
    let calls = Mutex::new(Vec::new());

    for (configured, binding, state, reply, expected_calls, error) in [
        (false, None, Ok(()), Reply::Exact, [].as_slice(), None),
        (
            true,
            None,
            Ok(()),
            Reply::Exact,
            ["resolve"].as_slice(),
            None,
        ),
        (
            true,
            Some(ready.clone()),
            Err("read"),
            Reply::Exact,
            ["resolve", "lookup"].as_slice(),
            Some("read"),
        ),
        (
            true,
            Some(changed),
            Ok(()),
            Reply::Exact,
            ["resolve", "lookup"].as_slice(),
            Some("scope"),
        ),
        (
            true,
            Some(ready.clone()),
            Ok(()),
            Reply::Other,
            ["resolve", "lookup", "exchange"].as_slice(),
            Some("reply"),
        ),
        (
            true,
            Some(ready.clone()),
            Ok(()),
            Reply::StaleBoot,
            ["resolve", "lookup", "exchange", "observe"].as_slice(),
            Some("boot"),
        ),
        (
            true,
            Some(ready.clone()),
            Ok(()),
            Reply::Exact,
            ["resolve", "lookup", "exchange", "observe"].as_slice(),
            None,
        ),
    ] {
        calls.lock().unwrap().clear();
        let source = Source {
            binding,
            calls: &calls,
        };
        let resolved = resolve_provider_tools(
            configured.then_some(&source),
            (&handle, &request, 7),
            |source, handle, request, fence| {
                Box::pin(async move {
                    assert_eq!(handle.as_str(), "held-runtime");
                    assert_eq!(request.operation_id, "tool-open");
                    assert_eq!(fence, 7);
                    source.calls.lock().unwrap().push("resolve");
                    Ok(source.binding.clone())
                })
            },
            Binding::scope,
            || async {
                calls.lock().unwrap().push("lookup");
                state?;
                Ok(("held-sandbox".to_owned(), 3))
            },
            |frame| {
                let calls = &calls;
                let proxy = &proxy;
                let exact_status = &exact_status;
                async move {
                    calls.lock().unwrap().push("exchange");
                    assert_eq!(frame, RequestFrame::ToolProxyStatus(proxy.clone()));
                    Ok(match reply {
                        Reply::Exact => ResponseFrame::ToolProxyStatus(exact_status.clone()),
                        Reply::Other => ResponseFrame::CacheSkillArchive {
                            sha256: "a".repeat(64),
                        },
                        Reply::StaleBoot => ResponseFrame::ToolProxyStatus(ToolProxyStatus {
                            boot_id: "bad".into(),
                            ..exact_status.clone()
                        }),
                    })
                }
            },
            |binding, status| {
                calls.lock().unwrap().push("observe");
                status.validate_for(&binding.proxy).map_err(|_| "boot")?;
                binding.observed = Some(status);
                Ok(())
            },
            |refusal| match refusal {
                ProviderToolRefusal::ChangedScope => "scope",
                ProviderToolRefusal::UnexpectedReply => "reply",
            },
        )
        .await;
        assert_eq!(*calls.lock().unwrap(), expected_calls);
        match error {
            Some(error) => assert_eq!(resolved, Err(error)),
            None if expected_calls.len() == 4 => {
                let observed = resolved.unwrap().unwrap();
                assert_eq!(observed.observed, Some(exact_status.clone()));
                assert_eq!(observed.proxy, ready.proxy);
            }
            None => assert_eq!(resolved, Ok(None)),
        }
    }
}
