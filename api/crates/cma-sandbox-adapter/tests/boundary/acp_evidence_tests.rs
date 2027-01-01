use cma_sandbox_adapter::acp_evidence::*;

#[test]
fn completion_envelope_edges() {
    let yes = completion_envelope(true, 1, "s", "s", "c", "c", "x", "x", 9_007_199_254_740_991);
    let drift = completion_envelope(true, 1, "s", "s", "c", "c", "x", "x", 9_007_199_254_740_992);
    let limit = completion_envelope(true, 1, "s", "s", "d", "c", "x", "x", 4);
    assert!(yes && !drift && !limit);
}

#[test]
fn completion_owner_edges() {
    let yes = completion_owner(("s", "b", "n", "o", 7), ("s", "b", "n", "o", 7));
    let drift = completion_owner(("s", "b", "n", "o", 7), ("s", "b", "n", "o", 8));
    let limit = completion_owner(("s", "b", "n", "o", 7), ("s", "b", "n", "p", 7));
    assert!(yes && !drift && !limit);
}

#[test]
fn current_scope_edges() {
    let yes = current_scope(1, "a", "a", 32);
    let drift = current_scope(1, "b", "a", 32);
    let limit = current_scope(1, "a", "a", 33);
    assert!(yes && !drift && !limit);
}

#[test]
fn current_width_edges() {
    let yes = current_width(256, 67);
    let drift = current_width(0, 67);
    let limit = current_width(256, 66);
    assert!(yes && !drift && !limit);
}

#[test]
fn digest_depth_edges() {
    let yes = digest_depth(64, false);
    let drift = digest_depth(65, false);
    let limit = digest_depth(64, true);
    assert!(yes && !drift && !limit);
}

#[test]
fn digest_room_edges() {
    let yes = digest_room(65535, 1);
    let drift = digest_room(65535, 2);
    let limit = digest_room(usize::MAX, 1);
    assert!(yes && !drift && !limit);
}

#[test]
fn output_continuity_edges() {
    let yes = output_continuity(17, 17, Some(40), 41);
    let drift = output_continuity(17, 17, Some(u64::MAX), 1);
    let limit = output_continuity(17, 18, None, 41);
    assert!(yes && !drift && !limit);
}

#[test]
fn acknowledged_cursor_edges() {
    let yes = acknowledged_cursor(4, 5);
    let drift = acknowledged_cursor(5, 5);
    let limit = acknowledged_cursor(5, 4);
    assert!(yes && !drift && !limit);
}

#[test]
fn output_startup_edges() {
    let yes = output_startup(63, 1, 64);
    let drift = output_startup(63, 2, 64);
    let limit = output_startup(usize::MAX, 1, 64);
    assert!(yes && !drift && !limit);
}

#[test]
fn active_prompt_edges() {
    let yes = active_prompt(Some("a"), "a");
    let drift = active_prompt(Some("b"), "a");
    let limit = active_prompt(None, "a");
    assert!(yes && !drift && !limit);
}

#[test]
fn permission_transport_edges() {
    let yes = permission_transport(1, false);
    let drift = permission_transport(1, true);
    let limit = permission_transport(0, false);
    assert!(yes && !drift && !limit);
}

#[test]
fn retained_restore_edges() {
    let yes = retained_restore(Some(-32601));
    let drift = retained_restore(Some(-32603));
    let limit = retained_restore(None);
    assert!(yes && !drift && !limit);
}

#[test]
fn session_reply_edges() {
    let yes = session_reply("a", None);
    let drift = session_reply("a", Some(None));
    let limit = session_reply("a", Some(Some("b")));
    assert!(yes && !drift && !limit);
}

#[test]
fn turn_scope_edges() {
    let yes = turn_scope(false, true);
    let drift = turn_scope(false, false);
    let limit = turn_scope(true, false);
    assert!(yes && !drift && limit);
}

#[test]
fn route_session_edges() {
    let yes = route_session("a", "a");
    let drift = route_session("a", "b");
    let limit = route_session("b", "a");
    assert!(yes && !drift && !limit);
}

#[test]
fn permission_reply_edges() {
    let yes = permission_reply(true, false);
    let drift = permission_reply(false, false);
    let limit = permission_reply(true, true);
    assert!(yes && !drift && !limit);
}

#[test]
fn prompt_restore_edges() {
    let yes = prompt_restore("x", Some("x"), true, Some("a"), "a");
    let drift = prompt_restore("x", Some("y"), true, Some("a"), "a");
    let limit = prompt_restore("x", Some("x"), false, Some("a"), "a");
    assert!(yes && !drift && !limit);
}

#[test]
fn resume_admission_edges() {
    let yes = resume_admission(true, true);
    let drift = resume_admission(true, false);
    let limit = resume_admission(false, false);
    assert!(yes && !drift && limit);
}

#[test]
fn subscription_output_edges() {
    let yes = subscription_output(true, true);
    let drift = subscription_output(true, false);
    let limit = subscription_output(false, false);
    assert!(yes && !drift && limit);
}

#[test]
fn budget_class_edges() {
    let yes = budget_class(true, false);
    let drift = budget_class(false, false);
    let limit = budget_class(false, true);
    assert!(yes && !drift && limit);
}

mod native_edges {
    use cma_runtime_wire::prompt_identity::PromptIdentity;
    use cma_sandbox_adapter::{
        acp::{ConversationState, Delivery},
        acp_open_completion::*,
        acp_output::{Position, HEADER_BYTES},
        acp_output_memory::OutputQueue,
        acp_recovery::PromptRecovery,
    };
    use serde_json::{json, Value};

    #[test]
    fn all_dialogue_digest_vectors() {
        let vectors: Vec<Value> = serde_json::from_str(include_str!(
            "open_completion_vectors.json"
        ))
        .unwrap();
        assert_eq!(vectors.len(), 11);
        for vector in &vectors {
            let cwd = vector["input"]["cwd"].as_str().unwrap();
            let tools = vector["input"]["mcpServers"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let digest = binding_digest(cwd, tools).unwrap();
            let planned = PreparedDigest::prepare(cwd, tools).unwrap();
            assert_eq!(digest, vector["bindingDigest"]);
            assert_eq!(planned.finish().unwrap(), digest);
        }
        assert!(PreparedDigest::prepare("relative", &[]).is_err());
        assert!(PreparedDigest::prepare("/", &[json!({"a":-2})]).is_err());
        assert!(PreparedDigest::prepare("/", &vec![json!({}); 33]).is_err());
        assert!(PreparedDigest::prepare("/", &[json!("x".repeat(65536))])
            .unwrap()
            .finish()
            .is_err());
    }
    #[test]
    fn unrelated_or_pending_conversation_is_never_adopted() {
        let digest = "a".repeat(67);
        let one = json!({"sessionId":"s","bindingDigest":digest});
        let view = |busy: bool, items: Vec<Value>| {
            serde_json::from_value::<CurrentOpens>(json!({"version":1,"challenge":"challenge","processNonce":"11111111-2222-4333-8444-555555555555","opening":busy,"sessions":items})).unwrap()
        };
        let current = view(false, vec![one.clone()]);
        assert!(
            matches!(current_choice(&current,"challenge",&digest),Ok(CurrentOpen::Adopt(id)) if id=="s")
        );
        assert!(current_choice(&current, "foreign", &digest).is_err());
        assert!(matches!(
            current_choice(&current, "challenge", "wrong"),
            Ok(CurrentOpen::Unproven)
        ));
        assert!(matches!(
            current_choice(&view(true, vec![one.clone()]), "challenge", &digest),
            Ok(CurrentOpen::InFlight)
        ));
        assert!(matches!(
            current_choice(
                &view(false, vec![one.clone(), one.clone()]),
                "challenge",
                &digest
            ),
            Ok(CurrentOpen::Unproven)
        ));
        assert!(current_choice(&view(false, vec![one; 33]), "challenge", &digest).is_err());
        let bad = json!({"sessionId":"bad\n","bindingDigest":digest});
        assert!(current_choice(&view(true, vec![bad]), "challenge", &digest).is_err());
    }

    #[test]
    fn only_a_fresh_bound_receipt_proves_the_same_open() {
        let original = json!({"complete": true, "version": 1, "sessionId": "same", "challenge": "ticket", "bindingDigest": "d", "processNonce": "11111111-2222-4333-8444-555555555555", "openGeneration": "fe111111-1333-4777-a333-cafe54321001", "sessionGeneration": 7});
        let read = |v: Value| serde_json::from_value::<CompletionReceipt>(v).unwrap();
        let first = read(original.clone());
        assert!(first.authentic("same", "ticket", "d"));
        assert!(!first.authentic("same", "stale", "d"));
        let mut next = original.clone();
        next["challenge"] = json!("retry");
        assert!(first.same_owner(&read(next.clone())));
        next["processNonce"] = json!("fe111111-1333-4777-a333-cafe54321003");
        assert!(read(next.clone()).authentic("same", "retry", "d"));
        assert!(!first.same_owner(&read(next)));
        let mut unexpected = original;
        unexpected["alternate"] = json!(false);
        assert!(serde_json::from_value::<CompletionReceipt>(unexpected).is_err());
    }

    #[test]
    fn session_monotonicity_and_initial_delivery() {
        let mut state = ConversationState::<u32, (), ()>::default();
        assert!(matches!(state.dispatch("one", 7, true), Delivery::Unowned));
        assert!(state.startup.is_empty());
        assert!(matches!(state.dispatch("one", 3, false), Delivery::Pending));
        assert!(state.activate("one", Some(())));
        assert!(!state.activate("other", None));
        assert!(matches!(
            state.dispatch("other", 5, false),
            Delivery::Foreign
        ));
        assert!(matches!(state.dispatch("one", 6, true), Delivery::Send(6)));
        assert_eq!(state.startup.len(), 1);
    }

    #[test]
    fn delayed_result_survives_newer_prompt_and_releases_once() {
        let first = PromptIdentity::new("one", 2, 9);
        let next = PromptIdentity::new("one", 2, 10);
        let mut state = PromptRecovery::<u32, ()>::new(Some(first.clone()), None);
        assert!(state.capture(next.as_str(), 99).is_none());
        assert!(state.expects(first.as_str()));
        assert!(state.capture(first.as_str(), 42).is_none());
        state.remember(next.clone());
        state.mark_completed(next.as_str());
        assert_eq!(state.verified(), Some(42));
        assert_eq!(state.verified(), None);
        assert!(state.capture(first.as_str(), 6).is_none());
    }
    #[test]
    fn exact_retained_frame() {
        let stream = uuid::Uuid::from_u128(1);
        let mut header = [0; HEADER_BYTES + 1];
        header[..16].copy_from_slice(stream.as_bytes());
        header[16..24].copy_from_slice(&u64::MAX.to_be_bytes());
        assert!(Position::parse(&header[..23], 0).is_none());
        assert!(Position::parse(&header, 0).is_none());
        let pos = Position::parse(&header, 1).unwrap();
        assert_eq!(
            pos.accept(stream, Some(u64::MAX - 1)),
            Some((stream, u64::MAX))
        );
        assert!(pos.accept(stream, Some(u64::MAX)).is_none());
        assert!(pos.accept(uuid::Uuid::nil(), None).is_none());
    }

    #[test]
    fn queue_releases_in_delivery_order() {
        use std::{cell::RefCell, rc::Rc};
        struct Hold(u8, Rc<RefCell<Vec<u8>>>);
        impl Drop for Hold {
            fn drop(&mut self) {
                self.1.borrow_mut().push(self.0);
            }
        }
        for bounded in [true, false] {
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut queue = OutputQueue::new(bounded);
            for i in 0..3 {
                queue.push_back(Hold(i, out.clone()));
            }
            let first = queue.pop_front().unwrap();
            assert!(out.borrow().is_empty());
            drop(first);
            assert_eq!(*out.borrow(), [0]);
            drop(queue);
            assert_eq!(*out.borrow(), [0, 1, 2]);
        }
    }
}

mod public_custody {
    use cma_sandbox_adapter::{
        acp_handshake::*, acp_permission, acp_retained_resume::restore, acp_turn,
    };
    use serde_json::{json, Value};

    #[test]
    fn native_greeting_rejects_lookalikes() {
        let probe = |frame: Value, expected: Option<&Value>| {
            greeting(Box::new(frame), expected, |_| Err(()))
        };
        let provider = json!({"code":-32002,"account":"original"});
        assert!(matches!(
            probe(json!({"error":provider}), Some(&provider)),
            Ok(Greeting::Existing)
        ));
        assert!(probe(json!({"error":{"code":-32002}}), Some(&provider)).is_err());
        assert!(probe(json!({}), Some(&Value::Null)).is_err());
        assert!(probe(json!({"error":null}), None).is_err());
    }

    #[test]
    fn capability_alone_never_rebinds_existing_authority() {
        let fresh = Greeting::Fresh(Box::new(
            json!({"agentCapabilities": {"mcpCapabilities": {"http": true}}}),
        ));
        let existing = Greeting::<Box<Value>>::Existing;
        assert_eq!(channel_tool(&fresh, None, false, false, |_| false), Ok(()));
        assert_eq!(
            channel_tool(&existing, None, true, true, |_| true),
            Err(SetupFailure::Unverified)
        );
        assert_eq!(
            channel_tool(&existing, Some("s"), false, false, |session| session == "s"),
            Ok(())
        );
        assert_eq!(
            provider_tool(&existing, Some("s"), true, true, || false, |_| true),
            Err(SetupFailure::Unverified)
        );
        assert_eq!(
            provider_tool(&existing, Some("s"), true, false, || true, |_| false),
            Ok(())
        );
        assert_eq!(
            access_tool(
                &existing,
                Some("s"),
                false,
                |session| session == "s",
                |_| false
            ),
            Ok(())
        );
        assert_eq!(
            access_tool(
                &existing,
                Some("x"),
                false,
                |session| session == "s",
                |_| false
            ),
            Err(SetupFailure::Unverified)
        );
    }
    #[tokio::test]
    async fn only_a_missing_method_may_issue_a_second_request() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let loads = AtomicU32::new(0);
        for (reply, expected) in [
            (json!({"error":{"code":-32601}}), Ok(())),
            (json!({"error":{"code":-32603}}), Err("rpc")),
            (json!({"sessionId":"other"}), Err("foreign")),
            (json!({"sessionId":null}), Err("foreign")),
            (json!({}), Ok(())),
        ] {
            let result = restore(
                "original",
                true,
                || async move { Ok(Box::new(reply)) },
                || async {
                    loads.fetch_add(1, Ordering::Relaxed);
                    Ok(Box::new(json!({"sessionId":"original"})))
                },
                |frame| {
                    if frame.get("error").is_some() {
                        Err("rpc")
                    } else {
                        Ok(frame)
                    }
                },
                || "foreign",
            )
            .await;
            assert_eq!(result, expected);
        }
        assert_eq!(loads.load(Ordering::Relaxed), 1);
        let lost = restore(
            "original",
            true,
            || async { Err::<Box<Value>, _>("timeout") },
            || async { panic!("ambiguous native resume must not retry") },
            Ok,
            || "foreign",
        )
        .await;
        assert_eq!(lost, Err("timeout"));
    }

    #[test]
    fn locator_ceiling() {
        let max = "x".repeat(128 * 1024);
        assert!(acp_permission::within_limit(&max));
        assert!(!acp_permission::within_limit(&format!("{max}x")));
        let restored = acp_permission::validate_locator(
            Some(&max),
            String::as_str,
            || "length",
            |s| Ok(s.len()),
        )
        .unwrap();
        assert_eq!(restored, Some(128 * 1024));
        let got = acp_permission::resolve(
            Some(7),
            Some(&8),
            || "absent",
            |_| panic!("overwrote the retained answer"),
        );
        assert_eq!(got, Ok(7));
        assert_eq!(
            acp_permission::resolve(None, None::<&u32>, || "absent", |v| Ok(*v)),
            Err("absent")
        );
    }

    #[test]
    fn native_error_precedes_failure_metadata_and_success() {
        let result = |frame: Value| {
            acp_turn::outcome(
                &frame,
                true,
                |message, _, _| message.to_owned(),
                || "unknown".to_owned(),
                |_| "accepted".to_owned(),
            )
        };
        let mut provider = json!({"result":{"stopReason":"end_turn"}});
        let mut nested = json!({"severity":"error","title":"declined"});
        for segment in ["sessionFailure", "air", "jetbrains", "_meta"] {
            nested = json!({(segment):nested});
        }
        provider["result"] = nested;
        assert_eq!(result(provider.clone()), "declined");
        provider["error"] = json!({"message":"rpc"});
        assert_eq!(result(provider), "rpc");
        assert_eq!(result(json!({})), "unknown");
    }

    #[test]
    fn foreign_root_is_refused() {
        use cma_sandbox_adapter::acp_open::require_owner;
        assert!(require_owner(Some(&1), &2, |binding, root| binding == root).is_err());
        assert!(require_owner(Some(&1), &1, |binding, root| binding == root).is_ok());
        assert!(require_owner(None::<&u8>, &1, |_, _| panic!("absent optional authority")).is_ok());
    }
}

mod storage_custody {
    use cma_sandbox_adapter::{
        acp_calls, acp_permission, acp_reader, acp_settings as settings, acp_settings_admitted,
    };
    use serde_json::json;

    #[test]
    fn settings_model_shape() {
        assert!(settings::model_allowed(&"x".repeat(256)));
        for bad in ["", " x", "x ", "x\u{7f}", &"x".repeat(257)] {
            assert!(!settings::model_allowed(bad));
        }
        assert!(settings::prompt_allowed(&"x".repeat(32 * 1024)));
        assert!(!settings::prompt_allowed(&"x".repeat(32 * 1024 + 1)));
        assert!(!settings::prompt_allowed("lower\0instruction"));
        let mut response = json!({"applied":true,"sessionId":"same","sha256":"admitted"});
        assert!(settings::confirmed(&response, "same", "admitted"));
        assert!(!settings::confirmed(&response, "same", "other"));
        assert!(!settings::confirmed(&response, "different", "admitted"));
        response["applied"] = json!("true");
        assert!(!settings::confirmed(&response, "same", "admitted"));
    }
    #[test]
    fn permission_boundaries() {
        let params = json!({"sessionId":"x","options":[{"optionId":"é"},null]});
        let plan = acp_permission::layout(&params).unwrap();
        let json_bytes = 3 * 6 + 3 * 128 + 256;
        assert_eq!(plan.retained, json_bytes * 2 + 64);
        assert_eq!(
            plan.temporary,
            6 * (size_of::<usize>() + size_of::<String>()) + 3 + json_bytes * 3
        );
    }
    #[tokio::test]
    async fn goal_query_fails_closed() {
        let never = async || -> Result<bool, ()> { panic!("unexpected native observation") };
        assert_eq!(
            acp_settings_admitted::goal_safe(None, false, never).await,
            Ok(false)
        );
        assert_eq!(
            acp_settings_admitted::goal_safe(Some(false), true, never).await,
            Ok(false)
        );
        assert_eq!(
            acp_settings_admitted::goal_safe(Some(true), true, never).await,
            Ok(true)
        );
        assert_eq!(
            acp_settings_admitted::goal_safe(None, true, async || Err("lost")).await,
            Err("lost")
        );
        assert_eq!(
            acp_settings_admitted::goal_safe(None, true, async || Ok::<_, ()>(true)).await,
            Ok(true)
        );
    }
    #[tokio::test]
    async fn pending_response_outlives_progress_shutdown() {
        use cma_sandbox_adapter::acp_calls::{wait, OutputProgress, WaitError};
        struct Closed;
        impl OutputProgress for Closed {
            fn advanced(&mut self) -> impl std::future::Future<Output = bool> + Send + '_ {
                std::future::ready(false)
            }
        }
        use std::time::Duration;
        for method in ["initialize", "session/load", "session/resume"] {
            assert!(acp_calls::follows_output(method));
        }
        assert!(!acp_calls::follows_output("session/prompt"));
        let result = wait(
            std::future::ready(Ok::<u8, ()>(3)),
            Duration::from_secs(60),
            Some(Closed),
        )
        .await;
        assert_eq!(result, Ok(3));
        let result = wait(
            std::future::ready(Err::<u8, _>(())),
            Duration::from_secs(60),
            Some(Closed),
        )
        .await;
        assert_eq!(result, Err(WaitError::Lost));
    }
    #[test]
    fn rpc_error_wins_even_with_a_result() {
        let both = Box::new(json!({"error":{"code":42},"result":"unexpected"}));
        let refused = acp_calls::result(
            both,
            |error| error["code"].clone(),
            |_| panic!("decoded an error as a result"),
        );
        assert_eq!(refused.unwrap_err(), json!(42));
        let success = Box::new(json!({"result":0}));
        assert_eq!(
            acp_calls::result(success, |_| (), |v| v).unwrap()["result"],
            0
        );
    }

    #[tokio::test]
    async fn activation_consumes_one_latch_or_fails_on_close() {
        struct Signal { latched: bool, open: bool }
        impl acp_reader::ActivationReceiver for Signal {
            fn take_latest(&mut self) -> bool {
                std::mem::take(&mut self.latched)
            }
            async fn changed(&mut self) -> bool {
                self.latched = self.open;
                self.open
            }
        }
        let mut signal = Some(Signal { latched: false, open: true });
        assert!(acp_reader::activated(&mut signal).await);
        assert!(!signal.as_ref().unwrap().latched);
        signal.as_mut().unwrap().open = false;
        assert!(!acp_reader::activated(&mut signal).await);
        assert!(acp_reader::legacy_lane(false));
        assert!(!acp_reader::legacy_lane(true));
    }

    #[tokio::test]
    async fn reader_ends_with_either_owner() {
        use std::future::{pending, ready};
        let mut acknowledgements = tokio::task::JoinSet::new();
        assert!(
            acp_reader::run_bounded(false, ready(()), &mut acknowledgements, ready(true)).await
        );
        assert!(!acp_reader::run_bounded(true, ready(()), &mut acknowledgements, pending()).await);
        assert!(!acp_reader::run_bounded(true, pending(), &mut acknowledgements, pending()).await);
    }
}

#[test]
fn output_capability_edges() {
    assert!(output_capability(1, 1));
    assert!(output_capability(1, u128::MAX));
    assert!(!output_capability(1, 0));
    assert!(!output_capability(0, 1));
    assert!(!output_capability(2, 1));
    assert!(!output_capability(u32::MAX, u128::MAX));
}
