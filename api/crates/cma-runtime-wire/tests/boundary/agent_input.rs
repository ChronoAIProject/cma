use cma_runtime_wire::agent::*;
use std::collections::BTreeMap;

fn options() -> RuntimeOptions {
    RuntimeOptions {
        model: Some("gpt-test".into()),
        reasoning_effort: ReasoningEffort::High,
        permission: PermissionLevel::Autonomous,
        own_credential: false,
        isolated_agent: false,
        working_directory: "/home/cma/repo/.worktrees/agent-a".into(),
        home_directory: "/home/cma/.cma/agents/agent-a/home".into(),
        slot: AgentSlot::new("agent-a"),
    }
}

fn skill() -> AgentSkill {
    AgentSkill {
        id: "review".into(),
        name: None,
        version: Some("7".into()),
        archive_sha256: "ab".repeat(32),
        source_url: "https://skills.example/review.tar.gz".into(),
    }
}

#[test]
fn agent_request_digests_keep_literal_streams() {
    let home = AgentHomeRequest::new(
        "agent:agent-a:home:create:v1",
        options(),
        "Inspect carefully.",
        vec![skill()],
    );
    let open = AgentOpenRequest::new(
        "agent:agent-a:open:v1",
        options(),
        Some("conversation-7".into()),
    );
    let close = AgentCloseRequest::new("agent:agent-a:close:v1", AgentSlot::new("agent-a"));
    let remove =
        AgentHomeRemoveRequest::new("agent:agent-a:home:remove:v1", AgentSlot::new("agent-a"));
    let plan = AgentHomePlan {
        operation_id: home.operation_id.clone(),
        request_sha256: home.request_sha256.clone(),
        agent_id: AgentSlot::new("agent-a"),
        files: vec![HomeFile {
            path: "AGENTS.md".into(),
            bytes: b"Inspect carefully.".to_vec(),
        }],
        symlinks: vec![HomeSymlink {
            path: "auth.json".into(),
            target: "/shared/auth.json".into(),
        }],
        skills: vec![skill()],
    };
    let launch = AgentLaunch {
        operation_id: open.operation_id.clone(),
        request_sha256: open.request_sha256.clone(),
        agent_id: AgentSlot::new("agent-a"),
        cwd: options().working_directory,
        home: options().home_directory,
        program: "agent-bridge".into(),
        args: vec!["--stdio".into()],
        env: BTreeMap::from([("AGENT_MODE".into(), "test".into())]),
    };

    assert_eq!(
        [
            home.request_sha256.as_str(),
            open.request_sha256.as_str(),
            close.request_sha256.as_str(),
            remove.request_sha256.as_str(),
            plan.payload_sha256().as_str(),
            launch.payload_sha256().as_str(),
        ],
        [
            "7594a829ef8dbe072630db33fc5d98da68f16740d80b5ac511ef1d35610f4584",
            "8c9cd7c60738544eb96a2fafbc8bb7c78f7a4f5a889a3a94b51540b1a6b5e1ca",
            "47a9a9cf05141b83ed00fbc42f4f4694138d386e62582a1ad6a0539410e25635",
            "3e5ed595a6404ed06f8475c7c4978b5cf056d4d728523979e7795f6fb1649e17",
            "d6e850ddbbf529add7ff102f38fd6711b99d0da2bb14fb7c1d9a6bcd44c293cc",
            "72f4fa8cb924668a96ceff7455166f0cffea17cd312eed4a05d3aee1c6dd50d8",
        ]
    );
}

#[test]
fn agent_home_digest_retains_conditional_suffixes() {
    let mut base = options();
    base.model = None;
    base.isolated_agent = true;
    let one = skill();
    let mut two = skill();
    two.name = Some("Names".into());
    two.id = "name-check".into();
    let cases = [
        (base.clone(), vec![one.clone(), two.clone()]),
        (base.clone(), vec![one.clone()]),
        (
            RuntimeOptions {
                isolated_agent: false,
                ..base.clone()
            },
            vec![one, two],
        ),
    ];
    let expected = [
        "405051650d74423e1257e8f2c3f1232f739734e17bc1cdecb1c0067188fadc0e",
        "a09d9890d7a5f92da2f833c4b259a9e940f79c86617f4bc2716fc2d0f746ea1e",
        "e09eeedc7e7881fbfab477ec909c44a5275fcd727916a31de0ba0744033c1eb5",
    ];
    for ((policy, skills), expected) in cases.into_iter().zip(expected) {
        let request = AgentHomeRequest::new("op", policy, "", skills);
        assert_eq!(request.request_sha256, expected);
    }
}
