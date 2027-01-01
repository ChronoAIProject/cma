use std::cell::RefCell;

use cma_runtime_wire::{
    agent_filesystem::{AgentFileReadReceipt, AgentFileWriteReceipt},
    runtime_status::{RuntimeStatus, RuntimeStatusRequest},
};
use cma_sandbox_adapter::{
    hosted_managed_context_policy::ContextToolAuthority,
    managed_context_admitted_goal::GoalInput,
    managed_context_admitted_transport::retained_layout,
    managed_context_binding::{binding_owned, relative_home},
    managed_context_goal::{goal_input, goal_receipt_matches},
    managed_context_guidance::{guidance_written, prepare_guidance},
    managed_context_instructions::{instruction_bytes_match, instruction_read},
    managed_context_relocation_policy::{
        file_read_bound, goal_input_capacity, instruction_capacity, instruction_path,
        same_instructions,
    },
    managed_context_status::ready_status,
    managed_context_transport::{tool_name, unique_tool_index},
    replace_managed_prefix, GuidanceRefusal,
};
use serde_json::json;

fn status() -> (RuntimeStatus, RuntimeStatusRequest) {
    let identity = RuntimeStatusRequest {
        sandbox_id: "sandbox".into(),
        generation: 3,
        home_identity: "a".repeat(43),
    };
    (
        RuntimeStatus {
            agent_browser: false,
            agent_filesystem: true,
            agent_attachment_upload: false,
            agent_skill_install: false,
            agent_skill_upgrade: false,
            agent_model_catalog: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            sandbox_id: identity.sandbox_id.clone(),
            generation: identity.generation,
            home_identity: identity.home_identity.clone(),
            boot_id: "b".repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 1,
            owner_watermark: None,
        },
        identity,
    )
}

#[test]
fn binding_ownership_stops_at_the_first_foreign_source() {
    for (root, backend, access, binding, provider, expected) in [
        (false, true, true, true, true, ""),
        (true, false, true, true, true, "b"),
        (true, true, false, true, true, "ba"),
        (true, true, true, false, true, "bai"),
        (true, true, true, true, false, "baip"),
        (true, true, true, true, true, "baipr"),
    ] {
        let calls = RefCell::new(String::new());
        let accepted = binding_owned(
            root,
            || {
                calls.borrow_mut().push('b');
                backend
            },
            || {
                calls.borrow_mut().push('a');
                Some((access, 7))
            },
            || {
                calls.borrow_mut().push('p');
                Some((provider, 9))
            },
            |observed| {
                calls.borrow_mut().push('i');
                assert_eq!(observed, 7);
                binding
            },
            |observed| {
                calls.borrow_mut().push('r');
                assert_eq!(observed, 9);
                true
            },
        );
        assert_eq!(accepted, expected == "baipr");
        assert_eq!(&*calls.borrow(), expected);
    }
    assert!(binding_owned(
        true,
        || true,
        || None::<(bool, ())>,
        || None::<(bool, ())>,
        |_| panic!("no optional Access binding"),
        |_| panic!("no optional Provider binding"),
    ));
}

#[test]
fn relative_home_uses_the_wire_path_rule() {
    assert_eq!(
        relative_home("/home/cma/.cma/agent"),
        Some("cma/.cma/agent")
    );
    assert_eq!(relative_home("/home/"), Some(""));
    for path in ["/home2/full", "/home/a/../b", "home/a", "/home//absolute"] {
        assert_eq!(relative_home(path), None);
    }
}

#[test]
fn prefix_replacement_preserves_exact_owner_bytes_and_replay_does_not_duplicate() {
    let prior = vec!["managed".into(), "managed\n\nlonger".into()];
    assert_eq!(
        replace_managed_prefix("managed\n\nlonger\n\nowner  \n", "new", &prior),
        Ok(Some("new\n\nowner  \n".into()))
    );
    assert_eq!(replace_managed_prefix("new", "new", &prior), Ok(None));
    assert_eq!(
        replace_managed_prefix("owner", "new", &vec!["valid".into(); 9]),
        Err(GuidanceRefusal::History)
    );
    assert_eq!(
        replace_managed_prefix(&"x".repeat(32_768), "new", &prior),
        Err(GuidanceRefusal::Capacity)
    );
}

#[test]
fn guidance_plan_preserves_the_original_file_and_runtime_fence() {
    let (runtime, _) = status();
    let path = "cma/.cma/agent/AGENTS.md";
    let prepared = prepare_guidance(
        "",
        "new",
        &[],
        std::borrow::Cow::Borrowed(&runtime),
        path,
        || "prior digest".into(),
    )
    .unwrap()
    .unwrap();
    let request = prepared.request;
    assert!(request.owner_access);
    assert!(!request.directory);
    assert!(request.protected_paths.is_empty());
    assert_eq!(request.sandbox_id, "sandbox");
    assert_eq!(request.runtime_generation, 3);
    assert_eq!(request.boot_id, "b".repeat(32));
    assert_eq!(request.path, path);
    assert_eq!(request.expected_sha256.as_deref(), Some("prior digest"));
    assert_eq!(request.content_base64, "bmV3");
    assert_eq!(prepared.bytes, 3);
    assert_eq!(
        prepared.sha256,
        "11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437"
    );
    assert!(prepare_guidance(
        "new",
        "new",
        &[],
        std::borrow::Cow::Borrowed(&runtime),
        path,
        || { panic!("a replay must not copy the old digest") }
    )
    .unwrap()
    .is_none());
    let mut receipt = AgentFileWriteReceipt {
        path: path.into(),
        sha256: prepared.sha256,
        size_bytes: 3,
    };
    assert!(guidance_written(&receipt, path, &receipt.sha256, 3));
    assert!(!guidance_written(&receipt, "other", &receipt.sha256, 3));
    assert!(!guidance_written(&receipt, path, "foreign digest", 3));
    receipt.size_bytes = 4;
    assert!(!guidance_written(&receipt, path, &receipt.sha256, 3));
}

#[test]
fn instruction_read_uses_exact_runtime_and_file_limits() {
    let (runtime, _) = status();
    let request = instruction_read(std::borrow::Cow::Owned(runtime), "cma/AGENTS.md".into());
    assert!(request.owner_access);
    assert!(request.protected_paths.is_empty());
    assert_eq!(request.home_identity, None);
    assert_eq!(request.sandbox_id, "sandbox");
    assert_eq!(request.runtime_generation, 3);
    assert_eq!(request.boot_id, "b".repeat(32));
    assert_eq!(request.path, "cma/AGENTS.md");
    assert_eq!(request.max_bytes, 32_768);
    let mut file = AgentFileReadReceipt {
        path: request.path,
        size_bytes: 3,
        sha256: "11507a0e2f5e69d5dfa40a62a1bd7b6ee57e6bcd85c67c9b8431b36fff21c437".into(),
        content_base64: "bmV3".into(),
    };
    assert!(instruction_bytes_match(&file, "new").unwrap());
    assert!(!instruction_bytes_match(&file, "NEW").unwrap());
    file.content_base64 = "not!".into();
    assert!(instruction_bytes_match(&file, "new").is_err());
}

#[test]
fn status_rejects_changed_native_identity_and_restore() {
    let (mut runtime, identity) = status();
    assert!(ready_status(&runtime, &identity));
    runtime.generation += 1;
    assert!(!ready_status(&runtime, &identity));
    runtime.generation = identity.generation;
    runtime.boot_id = "invalid".into();
    assert!(!ready_status(&runtime, &identity));
    runtime.boot_id = "b".repeat(32);
    runtime.restore_pending = true;
    runtime.installation_ready = false;
    runtime.agent_processes = 0;
    assert!(!ready_status(&runtime, &identity));
    runtime.restore_pending = false;
    runtime.installation_ready = true;
    runtime.agent_filesystem = false;
    assert!(!ready_status(&runtime, &identity));
}

#[test]
fn only_one_matching_tool_descriptor_can_be_replaced() {
    let name = tool_name(ContextToolAuthority::Access);
    assert_eq!(name, "cma_access");
    assert_eq!(tool_name(ContextToolAuthority::Provider), "cmaeg");
    let tool = json!({"name":name,"type":"http","headers":[]});
    let unrelated = json!({"name":"other"});
    assert_eq!(unique_tool_index(&[], name), None);
    assert_eq!(
        unique_tool_index(&[unrelated.clone(), tool.clone()], name),
        Some(1)
    );
    assert_eq!(
        unique_tool_index(&[tool.clone(), json!({"name":5}), tool.clone()], name),
        None
    );
    let mut legacy = vec![unrelated; 8192];
    legacy.push(tool.clone());
    assert_eq!(unique_tool_index(&legacy, name), Some(8192));
    legacy[0] = tool;
    assert_eq!(unique_tool_index(&legacy, name), None);
    assert_eq!(
        retained_layout::<u128>(),
        [16, 2 * size_of::<usize>(), align_of::<u128>()]
    );
}

#[test]
fn goal_checks_require_the_original_home_and_exact_receipt() {
    let path = "cma/agent/AGENTS.md";
    let session = "session\"\\\n";
    let plan = GoalInput::new(path, session).unwrap();
    assert_eq!(plan.reserved_bytes(), (15, 24 + 6 * (15 + session.len())));
    let encoded = plan.encode().unwrap();
    assert_eq!(encoded, goal_input(path, session).unwrap());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&encoded).unwrap(),
        json!({"home":"/home/cma/agent","session":session}),
    );
    assert!(GoalInput::new("cma/agent/other", session).is_none());
    assert!(goal_input("cma/agent/other", session).is_none());
    assert!(goal_receipt_matches(
        &json!({"version":1,"session":session,"goal_absent":true}),
        session
    ));
    for raw in [
        json!({"version":1,"session":"other","goal_absent":true}),
        json!({"version":1,"session":session,"goal_absent":false}),
        json!({"version":1,"session":session,"goal_absent":true,"extra":null}),
        json!({"version":"1","session":session,"goal_absent":true}),
    ] {
        assert!(!goal_receipt_matches(&raw, session));
    }
}

#[test]
fn instruction_path_edges() {
    assert!(instruction_path("cma/AGENTS.md", "cma/AGENTS.md"));
    assert!(!instruction_path("cma/other", "cma/AGENTS.md"));
    assert!(!instruction_path("", "cma/AGENTS.md"));
}

#[test]
fn file_read_bound_edges() {
    assert!(file_read_bound(32768, 43692));
    assert!(!file_read_bound(32769, 43692));
    assert!(!file_read_bound(32768, 43693));
}

#[test]
fn same_instructions_edges() {
    assert!(same_instructions(&[1, 2], &[1, 2]));
    assert!(!same_instructions(&[1, 2], &[2, 1]));
    assert!(!same_instructions(&[1, 2], &[1]));
}

#[test]
fn goal_input_capacity_edges() {
    assert_eq!(goal_input_capacity(10, 36), Some((16, 336)));
    assert_eq!(goal_input_capacity(usize::MAX, 0), None);
    assert_eq!(goal_input_capacity(0, usize::MAX), None);
}

#[test]
fn transport_selection_keeps_original_binding_identity() {
    use cma_sandbox_adapter::managed_context_transport::{select, ToolRoute, ToolTransport};
    type Transport = ToolTransport<u32, u64, Box<u32>, Box<u64>>;
    let access = Some(("access", &7u32));
    let provider = Some(("provider", &8u64));
    let none = None::<&Transport>;
    let no_access = None::<(&str, &u32)>;
    let no_provider = None::<(&str, &u64)>;
    assert!(select(access, provider, none).is_none());
    assert!(matches!(
        select(access, no_provider, none),
        Some(ToolRoute::Access(("access", 7)))
    ));
    assert!(matches!(
        select(no_access, provider, none),
        Some(ToolRoute::Provider(("provider", 8)))
    ));
    for value in [Transport::Access(9), Transport::AdmittedAccess(Box::new(9))] {
        assert!(select(no_access, provider, Some(&value)).is_none());
        let Some(ToolRoute::Access((source, binding))) = select(access, no_provider, Some(&value))
        else {
            panic!("lost access source");
        };
        assert_eq!(source, "access");
        assert_eq!(*binding, 9);
        let ToolRoute::Access(original) = value.binding() else {
            panic!("wrong family")
        };
        assert!(std::ptr::eq(binding, original));
    }
    for value in [
        Transport::Provider(Box::new(10)),
        Transport::AdmittedProvider(Box::new(10)),
    ] {
        assert!(select(access, no_provider, Some(&value)).is_none());
        let Some(ToolRoute::Provider((source, binding))) =
            select(no_access, provider, Some(&value))
        else {
            panic!("lost provider source");
        };
        assert_eq!(source, "provider");
        assert_eq!(*binding, 10);
        let ToolRoute::Provider(original) = value.binding() else {
            panic!("wrong family")
        };
        assert!(std::ptr::eq(binding, original));
    }
}

#[test]
fn admitted_snapshots_never_share_foreign_storage() {
    use cma_sandbox_adapter::managed_context_transport::ToolTransport;
    use std::sync::Arc;
    type Transport = ToolTransport<u32, u64, Arc<u32>, Arc<u64>>;
    let original = Arc::new(7u32);
    let held = Transport::AdmittedAccess(original.clone());
    let attach = |value: &Transport, same: bool| {
        value.attach(
            |v| Ok(Arc::new(*v)),
            |v| Ok(Arc::new(*v)),
            |owner| same && Arc::ptr_eq(owner, &original),
            |_| false,
            || "foreign",
        )
    };
    let Transport::AdmittedAccess(next) = attach(&held, true).unwrap() else {
        panic!("lost owner")
    };
    assert!(Arc::ptr_eq(&original, &next));
    assert!(matches!(attach(&held, false), Err("foreign")));
    assert!(matches!(
        attach(&Transport::AdmittedProvider(Arc::new(11)), true),
        Err("foreign")
    ));
    assert!(
        matches!(attach(&Transport::Access(13), false), Ok(Transport::AdmittedAccess(v)) if *v == 13)
    );
    assert!(
        matches!(attach(&Transport::Provider(Box::new(17)), false), Ok(Transport::AdmittedProvider(v)) if *v == 17)
    );
}

#[tokio::test]
async fn owned_operation_never_polls_a_foreign_provider() {
    use cma_sandbox_adapter::managed_context_admitted_transport::complete_owned;
    use std::cell::Cell;
    let polls = Cell::new(0);
    for (source, result, expected) in [
        (false, true, Err("foreign source")),
        (true, false, Err("foreign result")),
        (true, true, Ok(19)),
    ] {
        let task = async {
            polls.set(polls.get() + 1);
            Ok(19)
        };
        assert_eq!(
            complete_owned(
                Ok(task),
                |_| source,
                |v| *v == 19 && result,
                || "foreign source",
                || "foreign result"
            )
            .await,
            expected
        );
    }
    assert_eq!(polls.get(), 2);
    let failed = async { Err::<i32, _>("provider error") };
    let result = complete_owned(
        Ok(failed),
        |_| true,
        |_| panic!("read a failed request"),
        || "foreign",
        || "foreign",
    )
    .await;
    assert_eq!(result, Err("provider error"));
}

#[test]
fn instruction_capacity_edges() {
    assert_eq!(instruction_capacity(0), Some(10));
    assert_eq!(instruction_capacity(usize::MAX), None);
    assert_eq!(instruction_capacity(usize::MAX - 10), Some(usize::MAX));
}
