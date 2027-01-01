//! Exercise the URL and body encoders used by the hosted transport alongside
//! the public request and response types used by the supervisor.
use serde::{de::DeserializeOwned, Serialize};

use super::{HostedMutation, RuntimeEndpoint};
use crate::wire::{v4::*, AgentStartupAccessTool};
use crate::{
    AgentSkill, AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSlot, CommandReceipt,
    ConversationId, GithubCredentialRoute, GithubRepositoryScope, GithubRepositoryScopeNeed,
    HomeFile, HomeSymlink, PlatformServiceRoute, RuntimeCredential, WorkspaceSource,
};

#[track_caller]
fn assert_json<T: Serialize + DeserializeOwned + std::fmt::Debug + Eq>(value: T, literal: &str) {
    assert_eq!(serde_json::to_string(&value).unwrap(), literal);
    assert_eq!(serde_json::from_str::<T>(literal).unwrap(), value);
}

#[track_caller]
fn assert_post<T: Serialize + DeserializeOwned + std::fmt::Debug + Eq + Clone>(
    request: T,
    wrap: fn(T) -> HostedMutation,
    path: &str,
    literal: &str,
) {
    let endpoint = RuntimeEndpoint::parse("https://provider.example", "runtime.example").unwrap();
    let mutation = wrap(request.clone());
    assert_eq!(endpoint.v4_mutation(&mutation).unwrap().path(), path);
    assert_eq!(
        crate::hosted_provider_endpoint_policy::workspace_removal_audit(mutation.route()),
        path == "/runtime/workspaces/remove",
    );
    let routed = endpoint.for_mutation(Some(&mutation));
    assert!(routed.expects_mutation_response());
    assert_eq!(routed.requires_slot_binding(), path.ends_with("/purge") || literal.contains(r#""t":"stop_agent""#));
    // The client writes its own tag for control requests. Check both encoders.
    if let Some(control) = mutation.control_request() {
        assert_json(control, literal);
    } else {
        assert_json(request, literal);
    }
    assert_eq!(
        String::from_utf8(mutation.encode().unwrap()).unwrap(),
        literal
    );
}

fn credential() -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new("synthetic-only"),
        custody_generation: Some(4),
        github_route: None,
    }
}

fn commands() -> CommandPlan {
    CommandPlan {
        commands: vec!["true".into()],
        timeout_seconds: 10,
        total_timeout_seconds: 20,
        output_limit_bytes: 256,
    }
}

fn workspace() -> WorkspacePlan {
    WorkspacePlan {
        workspace_id: "ws".into(),
        name: "repo".into(),
        source: WorkspaceSource::Init,
        clone_depth: 1,
        repository_connection_id: None,
    }
}

fn published() -> PublishedWorkspace {
    PublishedWorkspace {
        workspace_id: "ws".into(),
        name: "repo".into(),
        path: "/fixture/repo".into(),
        resolved_commit: "head".into(),
        source_commit: None,
    }
}

#[test]
fn bootstrap_runtime() {
    assert_post(
        BootstrapRuntimeRequest::new(
            7,
            BootstrapRuntimePayload {
                rt_op_id: "op".into(),
                credential: credential(),
                install: commands(),
                default_workspace: workspace(),
            },
        ),
        HostedMutation::Bootstrap,
        "/runtime/bootstrap",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","credential":{"value":"synthetic-only","custody_generation":4},"#,
            r#""install":{"commands":["true"],"timeout_s":10,"total_timeout_s":20,"output_limit":256},"#,
            r#""default_workspace":{"workspace_id":"ws","name":"repo","source":{"type":"init"},"clone_depth":1}}}"#,
        ),
    );
    assert_json(
        BootstrapRuntimeResponse::new(
            7,
            BootstrapRuntimeReceipt {
                rt_op_id: "op".into(),
                default_workspace: published(),
                install_commands: vec![CommandReceipt {
                    index: 0,
                    exit_code: 0,
                    stdout_sha256: "out".into(),
                    stderr_sha256: "err".into(),
                }],
            },
        ),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","default_workspace":{"workspace_id":"ws","name":"repo","#,
            r#""path":"/fixture/repo","resolved_commit":"head"},"install_commands":["#,
            r#"{"index":0,"exit_code":0,"stdout_sha256":"out","stderr_sha256":"err"}]}}"#,
        ),
    );
}

#[test]
fn bootstrap_prepared_runtime() {
    assert_post(
        BootstrapPreparedRuntimeRequest::new(
            7,
            BootstrapPreparedRuntimePayload {
                rt_op_id: "op".into(),
                install: commands(),
            },
        ),
        HostedMutation::BootstrapPrepared,
        "/runtime/bootstrap/prepared",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","#,
            r#""install":{"commands":["true"],"timeout_s":10,"total_timeout_s":20,"output_limit":256}}}"#,
        ),
    );
    assert_json(
        BootstrapPreparedRuntimeResponse::new(
            7,
            BootstrapPreparedRuntimeReceipt {
                rt_op_id: "op".into(),
                install_request_sha256: "digest".into(),
                install_commands: vec![],
            },
        ),
        r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","install_request_sha256":"digest","install_commands":[]}}"#,
    );
}

#[test]
fn rotate_credential() {
    let mut plan = credential();
    plan.github_route = Some(GithubCredentialRoute {
        service_id: "service".into(),
        catalog_id: "catalog".into(),
        other_services: vec![PlatformServiceRoute {
            service_id: "other".into(),
            slug: "fixture".into(),
            catalog_id: Some("second".into()),
        }],
        repository_scope: Some(GithubRepositoryScope {
            repository: "fixture/repo".into(),
            required_scope: GithubRepositoryScopeNeed::PublicRepo,
            manage_url: "https://example.test/keys/service".into(),
        }),
    });
    assert_post(
        RotateCredentialRequest::new(
            7,
            RotateCredentialPayload {
                rt_op_id: "op".into(),
                credential: plan,
            },
        ),
        HostedMutation::RotateCredential,
        "/runtime/control",
        concat!(
            r#"{"t":"rotate_credential","d":{"authority_fence":7,"request":{"rt_op_id":"op","#,
            r#""credential":{"value":"synthetic-only","custody_generation":4,"github_route":{"service_id":"service","#,
            r#""catalog_id":"catalog","other_services":[{"service_id":"other","slug":"fixture","catalog_id":"second"}],"#,
            r#""repository_scope":{"repository":"fixture/repo","required_scope":"public_repo","#,
            r#""manage_url":"https://example.test/keys/service"}}}}}}"#,
        ),
    );
    assert_json(
        ControlResponse::RotateCredential(RotateCredentialResponse::new(
            7,
            RotateCredentialReceipt {
                rt_op_id: "op".into(),
                installed: true,
            },
        )),
        r#"{"t":"rotate_credential","d":{"authority_fence":7,"receipt":{"rt_op_id":"op","installed":true}}}"#,
    );
}

#[test]
fn initialize_workspace() {
    assert_post(
        InitializeWorkspaceRequest::new(
            7,
            InitializeWorkspacePayload {
                rt_op_id: "op".into(),
                workspace: WorkspacePlan {
                    source: WorkspaceSource::Clone {
                        url: "https://example.test/repo".into(),
                        reference: Some("main".into()),
                    },
                    repository_connection_id: Some("connection".into()),
                    ..workspace()
                },
                setup: commands(),
            },
        ),
        HostedMutation::InitializeWorkspace,
        "/runtime/workspaces/initialize",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","workspace":{"workspace_id":"ws","name":"repo","#,
            r#""source":{"type":"clone","url":"https://example.test/repo","reference":"main"},"#,
            r#""clone_depth":1,"repository_connection_id":"connection"},"#,
            r#""setup":{"commands":["true"],"timeout_s":10,"total_timeout_s":20,"output_limit":256}}}"#,
        ),
    );
    assert_json(
        InitializeWorkspaceResponse::new(
            7,
            InitializeWorkspaceReceipt {
                rt_op_id: "op".into(),
                workspace: PublishedWorkspace {
                    source_commit: Some("source".into()),
                    ..published()
                },
                setup_commands: vec![],
            },
        ),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","workspace":{"workspace_id":"ws","name":"repo","#,
            r#""path":"/fixture/repo","resolved_commit":"head","source_commit":"source"},"setup_commands":[]}}"#,
        ),
    );
    assert_json(
        InitializeWorkspaceFailureResponse::Discarded(InitializeWorkspaceFailureEvidence {
            rt_op_id: "op".into(),
            workspace_id: "ws".into(),
            name: "repo".into(),
            authority_fence: 7,
            reason: "setup failed".into(),
        }),
        concat!(
            r#"{"code":"workspace_initialize_discarded","rt_op_id":"op","workspace_id":"ws","#,
            r#""name":"repo","authority_fence":7,"reason":"setup failed"}"#,
        ),
    );
    assert_json(
        InitializeWorkspaceCheckpoint {
            rt_op_id: "op".into(),
            stage: InitializeWorkspaceStage::SetupDone,
            resolved_commit: "head".into(),
        },
        r#"{"rt_op_id":"op","stage":"setup_done","resolved_commit":"head"}"#,
    );
}

#[test]
fn remove_workspace() {
    assert_post(
        RemoveWorkspaceRequest::new(
            7,
            RemoveWorkspacePayload {
                rt_op_id: "op".into(),
                workspace_id: "ws".into(),
                name: "repo".into(),
                agent_slots: vec![AgentSlot::new("agent-1")],
            },
        ),
        HostedMutation::RemoveWorkspace,
        "/runtime/workspaces/remove",
        r#"{"authority_fence":7,"request":{"rt_op_id":"op","workspace_id":"ws","name":"repo","agent_slots":["agent-1"]}}"#,
    );
    assert_json(
        RemoveWorkspaceResponse::new(
            7,
            RemoveWorkspaceReceipt {
                rt_op_id: "op".into(),
                workspace_id: "ws".into(),
            },
        ),
        r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","workspace_id":"ws"}}"#,
    );
}

fn worktree() -> WorktreeTarget {
    WorktreeTarget {
        workspace: "repo".into(),
        name: "branch".into(),
    }
}

fn resources() -> AgentResourcePlan {
    AgentResourcePlan {
        agent_id: AgentSlot::new("agent-1"),
        worktree: worktree(),
        base: "main".into(),
        files: vec![],
        symlinks: vec![],
        skills: vec![],
    }
}

fn prepared() -> PreparedAgentResources {
    PreparedAgentResources {
        agent_id: AgentSlot::new("agent-1"),
        worktree_path: "/fixture/branch".into(),
        branch: "branch".into(),
        base_commit: "base".into(),
        home: "/fixture/home".into(),
    }
}

fn launch() -> AgentProcessPlan {
    AgentProcessPlan {
        program: "fixture".into(),
        args: vec!["serve".into()],
        env: [("MODE".into(), "test".into())].into(),
    }
}

fn skill() -> AgentSkill {
    AgentSkill {
        id: "review".into(),
        name: Some("Review".into()),
        version: Some("1".into()),
        archive_sha256: "archive".into(),
        source_url: "https://example.test/skill".into(),
    }
}

#[test]
fn open_agent_complete() {
    let mut request = OpenAgentCompleteRequest::new(
        7,
        OpenAgentCompletePayload {
            rt_op_id: "op".into(),
            resources: AgentResourcePlan {
                files: vec![HomeFile {
                    path: "file".into(),
                    bytes: vec![97],
                }],
                symlinks: vec![HomeSymlink {
                    path: "link".into(),
                    target: "file".into(),
                }],
                skills: vec![skill()],
                ..resources()
            },
            launch: launch(),
        },
    );
    request.startup_access_tool = Some(AgentStartupAccessTool::new(
        "https://example.test/api/v1/agent-tools".into(),
        RuntimeCredential::new("synthetic-only"),
    ));
    assert_post(
        request,
        HostedMutation::OpenComplete,
        "/runtime/agents/open-complete",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","resources":{"agent_id":"agent-1","#,
            r#""worktree":{"workspace":"repo","name":"branch"},"base":"main","files":[{"path":"file","bytes":[97]}],"#,
            r#""symlinks":[{"path":"link","target":"file"}],"skills":[{"id":"review","name":"Review","version":"1","#,
            r#""archive_sha256":"archive","source_url":"https://example.test/skill"}]},"#,
            r#""launch":{"program":"fixture","args":["serve"],"env":{"MODE":"test"}}},"#,
            r#""startup_access_tool":{"endpoint":"https://example.test/api/v1/agent-tools","credential":"synthetic-only"}}"#,
        ),
    );
    assert_json(
        OpenAgentCompleteResponse::new(
            7,
            OpenAgentCompleteReceipt {
                rt_op_id: "op".into(),
                resources: prepared(),
                conversation_id: ConversationId::new("chat"),
            },
        ),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","resources":{"agent_id":"agent-1","#,
            r#""worktree_path":"/fixture/branch","branch":"branch","base_commit":"base","home":"/fixture/home"},"#,
            r#""conversation_id":"chat"}}"#,
        ),
    );
}

#[test]
fn read_open_agent_notice() {
    assert_json(
        ReadOpenAgentNoticeRequest::new_v4(
            7,
            ReadOpenAgentNoticePayload {
                rt_op_id: "op".into(),
                slot: AgentSlot::new("agent-1"),
            },
            MutationProvenance {
                originating_fence: 3,
                runtime: RuntimeIdentity {
                    sandbox_id: "sandbox".into(),
                    generation: 2,
                    home_identity: "home".into(),
                    boot_id: "boot".into(),
                },
                workspace_id: Some("ws".into()),
            },
        ),
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","slot":"agent-1"},"provenance":{"originating_fence":3,"#,
            r#""runtime":{"sandbox_id":"sandbox","generation":2,"home_identity":"home","boot_id":"boot"},"workspace_id":"ws"}}"#,
        ),
    );
    assert_json(
        ReadOpenAgentNoticeResponse::new(
            7,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: "op".into(),
                notice: Some(OpenAgentSignInNotice {
                    url: "https://example.test/notice".into(),
                    code: Some("sample".into()),
                    message: Some("continue".into()),
                }),
            },
        ),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","notice":{"url":"https://example.test/notice","#,
            r#""code":"sample","message":"continue"}}}"#,
        ),
    );
    assert_json(
        ReadOpenAgentNoticeResponse::new(
            7,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: "op".into(),
                notice: None,
            },
        ),
        r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","notice":null}}"#,
    );
}

#[test]
fn purge_agent_slot() {
    assert_post(
        PurgeAgentSlotRequest::new(
            7,
            PurgeAgentSlotPayload {
                rt_op_id: "op".into(),
                slot: AgentSlot::new("agent-1"),
                worktree: Some(worktree()),
            },
        ),
        HostedMutation::PurgeSlot,
        "/runtime/agents/agent-1/purge",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","slot":"agent-1","#,
            r#""worktree":{"workspace":"repo","name":"branch"}}}"#,
        ),
    );
    assert_json(
        PurgeAgentSlotResponse::new(
            7,
            PurgeAgentSlotReceipt {
                rt_op_id: "op".into(),
                slot: AgentSlot::new("agent-1"),
            },
        ),
        r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","slot":"agent-1"}}"#,
    );
}

#[test]
fn prepare_agent_resources() {
    assert_post(
        PrepareAgentResourcesRequest::new(
            7,
            PrepareAgentResourcesPayload {
                rt_op_id: "op".into(),
                credential: credential(),
                resources: resources(),
                conversation_id: ConversationId::new("chat"),
                launch: launch(),
            },
        ),
        HostedMutation::PrepareResources,
        "/runtime/control",
        concat!(
            r#"{"t":"prepare_agent_resources_v4","d":{"authority_fence":7,"request":{"rt_op_id":"op","#,
            r#""credential":{"value":"synthetic-only","custody_generation":4},"resources":{"agent_id":"agent-1","#,
            r#""worktree":{"workspace":"repo","name":"branch"},"base":"main","files":[],"symlinks":[],"skills":[]},"#,
            r#""conversation_id":"chat","launch":{"program":"fixture","args":["serve"],"env":{"MODE":"test"}}}}}"#,
        ),
    );
    assert_json(
        ControlResponse::PrepareAgentResources(PrepareAgentResourcesResponse::new(
            7,
            PrepareAgentResourcesReceipt {
                rt_op_id: "op".into(),
                resources: prepared(),
                conversation_id: ConversationId::new("chat"),
                output_stream_id: uuid::Uuid::from_u128(1),
            },
        )),
        concat!(
            r#"{"t":"prepare_agent_resources_v4","d":{"authority_fence":7,"receipt":{"rt_op_id":"op","#,
            r#""resources":{"agent_id":"agent-1","worktree_path":"/fixture/branch","branch":"branch","#,
            r#""base_commit":"base","home":"/fixture/home"},"conversation_id":"chat","#,
            r#""output_stream_id":"00000000-0000-0000-0000-000000000001"}}}"#,
        ),
    );
}

fn reopen() -> ReopenAgent {
    ReopenAgent {
        agent_id: AgentSlot::new("agent-1"),
        conversation_id: ConversationId::new("chat"),
        cwd: "/fixture/branch".into(),
        home: "/fixture/home".into(),
        launch: launch(),
    }
}

fn reopened() -> Reopened {
    Reopened {
        agent_id: AgentSlot::new("agent-1"),
        conversation_id: ConversationId::new("chat"),
    }
}

#[test]
fn restore_and_reopen_batch() {
    assert_post(
        RestoreAndReopenBatchRequest::new(
            7,
            RestoreAndReopenBatchPayload {
                rt_op_id: "op".into(),
                credential: credential(),
                pending_dir_tombstones: vec![RetainedDirectoryTombstone {
                    home_identity: "home".into(),
                    incarnation_id: "old".into(),
                    path: "/fixture/old".into(),
                }],
                agents: vec![
                    reopen(),
                    ReopenAgent {
                        agent_id: AgentSlot::new("agent-2"),
                        conversation_id: ConversationId::new("other"),
                        cwd: "/fixture/other".into(),
                        home: "/fixture/other-home".into(),
                        launch: launch(),
                    },
                ],
            },
        ),
        HostedMutation::RestoreAndReopen,
        "/runtime/restore-reopen-batch",
        concat!(
            r#"{"authority_fence":7,"request":{"rt_op_id":"op","credential":{"value":"synthetic-only","custody_generation":4},"#,
            r#""pending_dir_tombstones":[{"home_identity":"home","incarnation_id":"old","path":"/fixture/old"}],"#,
            r#""agents":[{"agent_id":"agent-1","conversation_id":"chat","cwd":"/fixture/branch","home":"/fixture/home","#,
            r#""launch":{"program":"fixture","args":["serve"],"env":{"MODE":"test"}}},"#,
            r#"{"agent_id":"agent-2","conversation_id":"other","cwd":"/fixture/other","home":"/fixture/other-home","#,
            r#""launch":{"program":"fixture","args":["serve"],"env":{"MODE":"test"}}}]}}"#,
        ),
    );
    assert_json(
        RestoreAndReopenBatchResponse::new(
            7,
            RestoreAndReopenBatchReceipt {
                rt_op_id: "op".into(),
                agents: vec![
                    AgentReopenOutcome::Reopened(reopened()),
                    AgentReopenOutcome::AgentFault(AgentFault {
                        agent_id: AgentSlot::new("agent-2"),
                        code: "load_failed".into(),
                        detail: "unavailable".into(),
                    }),
                ],
            },
        ),
        concat!(
            r#"{"authority_fence":7,"receipt":{"rt_op_id":"op","agents":["#,
            r#"{"type":"reopened","agent_id":"agent-1","conversation_id":"chat"},"#,
            r#"{"type":"agent_fault","agent_id":"agent-2","code":"load_failed","detail":"unavailable"}]}}"#,
        ),
    );
}

#[test]
fn restart_agent() {
    assert_post(
        RestartAgentRequest::new(
            7,
            RestartAgentPayload {
                rt_op_id: "op".into(),
                agent: reopen(),
            },
        ),
        HostedMutation::Restart,
        "/runtime/control",
        concat!(
            r#"{"t":"restart_agent","d":{"authority_fence":7,"request":{"rt_op_id":"op","agent":{"agent_id":"agent-1","#,
            r#""conversation_id":"chat","cwd":"/fixture/branch","home":"/fixture/home","#,
            r#""launch":{"program":"fixture","args":["serve"],"env":{"MODE":"test"}}}}}}"#,
        ),
    );
    assert_json(
        ControlResponse::RestartAgent(RestartAgentResponse::new(
            7,
            RestartAgentReceipt {
                rt_op_id: "op".into(),
                reopened: reopened(),
            },
        )),
        concat!(
            r#"{"t":"restart_agent","d":{"authority_fence":7,"receipt":{"rt_op_id":"op","#,
            r#""reopened":{"agent_id":"agent-1","conversation_id":"chat"}}}}"#,
        ),
    );
}

#[test]
fn stop_agent() {
    assert_post(
        StopAgentRequest::new(
            7,
            StopAgentPayload {
                rt_op_id: "op".into(),
                slot: AgentSlot::new("agent-1"),
            },
        ),
        HostedMutation::Stop,
        "/runtime/control",
        r#"{"t":"stop_agent","d":{"authority_fence":7,"request":{"rt_op_id":"op","slot":"agent-1"}}}"#,
    );
    assert_json(
        ControlResponse::StopAgent(StopAgentResponse::new(
            7,
            StopAgentReceipt {
                rt_op_id: "op".into(),
                slot: AgentSlot::new("agent-1"),
                live_processes: 0,
            },
        )),
        r#"{"t":"stop_agent","d":{"authority_fence":7,"receipt":{"rt_op_id":"op","slot":"agent-1","live_processes":0}}}"#,
    );
    assert_json(
        MutationRefusal::StaleFence { current_fence: 8 },
        r#"{"code":"stale_fence","current_fence":8}"#,
    );
}

#[test]
fn install_skill() {
    let install = AgentSkillInstallRequest {
        operation_id: "install".into(),
        request_sha256: "digest".into(),
        agent_id: AgentSlot::new("agent-1"),
        skill: skill(),
        upgrade: Some(Box::new(crate::AgentSkillUpgrade {
            sequence: 2,
            previous: AgentSkill {
                version: Some("0".into()),
                ..skill()
            },
            previous_receipt: None,
        })),
    };
    let installed = AgentSkillInstallReceipt::from_request(&install);
    assert_post(
        InstallSkillRequest::new(
            7,
            InstallSkillPayload {
                rt_op_id: "op".into(),
                install,
            },
        ),
        HostedMutation::InstallSkill,
        "/runtime/control",
        concat!(
            r#"{"t":"install_skill","d":{"authority_fence":7,"request":{"rt_op_id":"op","#,
            r#""install":{"operation_id":"install","request_sha256":"digest","agent_id":"agent-1","#,
            r#""skill":{"id":"review","name":"Review","version":"1","archive_sha256":"archive","#,
            r#""source_url":"https://example.test/skill"},"upgrade":{"sequence":2,"previous":{"id":"review","#,
            r#""name":"Review","version":"0","archive_sha256":"archive","source_url":"https://example.test/skill"},"#,
            r#""previous_receipt":null}}}}}"#,
        ),
    );
    assert_json(
        ControlResponse::InstallSkill(InstallSkillResponse::new(
            7,
            InstallSkillReceipt {
                rt_op_id: "op".into(),
                installed,
            },
        )),
        concat!(
            r#"{"t":"install_skill","d":{"authority_fence":7,"receipt":{"rt_op_id":"op","installed":{"operation_id":"install","#,
            r#""request_sha256":"digest","agent_id":"agent-1","skill_id":"review","archive_sha256":"archive"}}}}"#,
        ),
    );
}

#[test]
fn stale_turn_stop() {
    use crate::stale_turn::{SealedOutput, StaleTurnSeal, StaleTurnTarget};

    let target = StaleTurnTarget {
        sandbox_id: "sandbox".into(),
        slot: AgentSlot::new("agent-1"),
        runtime: crate::RuntimeHandle::new("runtime"),
        runtime_boot: "boot".into(),
        runtime_generation: 2,
        conversation_id: "chat".into(),
        conversation_generation: 3,
        command_id: "command".into(),
        operation_sequence: 4,
        turn_sequence: 5,
        writer_epoch: 6,
        stream_id: Some("stream".into()),
    };
    assert_json(
        StaleTurnStopRequest {
            rt_op_id: "op".into(),
            target: target.clone(),
        },
        concat!(
            r#"{"rt_op_id":"op","target":{"sandbox_id":"sandbox","slot":"agent-1","runtime":"runtime","#,
            r#""runtime_boot":"boot","runtime_generation":2,"conversation_id":"chat","conversation_generation":3,"#,
            r#""command_id":"command","operation_sequence":4,"turn_sequence":5,"writer_epoch":6,"stream_id":"stream"}}"#,
        ),
    );
    assert_json(
        StaleTurnSeal {
            version: 1,
            target,
            prompt_id: "prompt".into(),
            stop_receipt_id: "op".into(),
            output: SealedOutput::Empty {
                stream_id: "stream".into(),
            },
        },
        concat!(
            r#"{"version":1,"target":{"sandbox_id":"sandbox","slot":"agent-1","runtime":"runtime","#,
            r#""runtime_boot":"boot","runtime_generation":2,"conversation_id":"chat","conversation_generation":3,"#,
            r#""command_id":"command","operation_sequence":4,"turn_sequence":5,"writer_epoch":6,"stream_id":"stream"},"#,
            r#""prompt_id":"prompt","stop_receipt_id":"op","output":{"position":"empty","stream_id":"stream"}}"#,
        ),
    );
}
