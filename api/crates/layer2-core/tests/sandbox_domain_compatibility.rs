use cma_sandbox_domain::{admission, status as domain, SandboxModelError};
use layer2_core::{
    sandbox::{self, lifecycle},
    sandbox_metrics,
};

fn same<T>(_: T, _: T) {}

#[test]
fn status_paths_reexport_the_original_types_and_methods() {
    let _: domain::SandboxStatus = sandbox::SandboxStatus::Active;
    let _: domain::WorkspaceStatus = sandbox::WorkspaceStatus::Ready;
    let _: domain::WorktreeStatus = sandbox::WorktreeStatus::Ready;
    let _: domain::AgentStatus = sandbox::AgentStatus::Ready;
    let _: SandboxModelError = sandbox::SandboxModelError::invalid_value("fixture");
    let _: sandbox::SandboxStatus = lifecycle::SandboxStatus::Paused;
    let _: sandbox::WorkspaceStatus = lifecycle::WorkspaceStatus::Removing;
    let _: sandbox::AgentStatus = lifecycle::AgentStatus::Stopping;
    let _: domain::SandboxStatus = sandbox_metrics::Status::Active;
    let _: domain::SandboxStatus = sandbox_metrics::query::Status::Active;
    same(
        sandbox::SandboxStatus::transition,
        domain::SandboxStatus::transition,
    );
    same(
        sandbox::WorkspaceStatus::transition,
        domain::WorkspaceStatus::transition,
    );
    same(
        sandbox::WorktreeStatus::transition,
        domain::WorktreeStatus::transition,
    );
    same(
        sandbox::AgentStatus::transition,
        domain::AgentStatus::transition,
    );
    same(
        sandbox::SandboxStatus::runtime_update_blocked_reason,
        domain::SandboxStatus::runtime_update_blocked_reason,
    );
    assert_eq!(
        lifecycle::TERMINAL_STATUS_NAMES,
        ["retired", "deleted", "removed"]
    );
}

#[test]
fn admission_path_reexports_the_original_function_and_types() {
    same(lifecycle::admit, admission::classify_request);
    let state: admission::AdmissionState<'_> =
        lifecycle::AdmissionState::new(lifecycle::SandboxStatus::Retiring);
    let request: admission::AdmissionRequest<'_> =
        lifecycle::AdmissionRequest::DeleteAgent(lifecycle::AgentStatus::Working);
    let decision: lifecycle::AdmissionDecision = admission::classify_request(state, request);
    assert_eq!(decision, lifecycle::AdmissionDecision::Idempotent);
}

#[test]
fn historical_status_methods_work_in_const_context() {
    const NAMES: [&str; 7] = [
        sandbox::SandboxStatus::Reviving.name(),
        lifecycle::WorkspaceStatus::Removing.name(),
        sandbox::WorktreeStatus::Creating.name(),
        lifecycle::AgentStatus::WaitingApproval.name(),
        sandbox::SandboxStatus::Paused.as_str(),
        sandbox::WorkspaceStatus::Ready.as_str(),
        sandbox::AgentStatus::Starting.as_str(),
    ];
    assert_eq!(
        NAMES,
        [
            "reviving",
            "removing",
            "creating",
            "waiting_approval",
            "paused",
            "ready",
            "starting",
        ]
    );

    const {
        assert!(lifecycle::SandboxStatus::Active.accepts_work());
        assert!(lifecycle::SandboxStatus::Retired.is_terminal());
        assert!(lifecycle::WorkspaceStatus::Removed.is_terminal());
        assert!(lifecycle::AgentStatus::WaitingApproval.is_live());
        assert!(lifecycle::AgentStatus::Deleted.is_terminal());
    }
}

#[test]
fn historical_const_exports_and_metrics_aliases_stay_interoperable() {
    const TERMINAL: [&str; 3] = lifecycle::TERMINAL_STATUS_NAMES;
    assert_eq!(TERMINAL, ["retired", "deleted", "removed"]);

    const FIELD_ERROR: SandboxModelError = sandbox::SandboxModelError::invalid_value("fixture");
    let expected_error = SandboxModelError::invalid_value("fixture");
    assert_eq!(FIELD_ERROR, expected_error);
    assert_eq!(FIELD_ERROR.to_string(), "invalid fixture");

    const STATE: lifecycle::AdmissionState<'static> =
        lifecycle::AdmissionState::new(lifecycle::SandboxStatus::Retiring);
    let expected_state = admission::AdmissionState::new(domain::SandboxStatus::Retiring);
    assert_eq!(STATE, expected_state);

    const ALIAS_TAGS: [&str; 4] = [
        sandbox_metrics::Status::Reviving.name(),
        sandbox_metrics::Status::Paused.as_str(),
        sandbox_metrics::query::Status::Rotating.name(),
        sandbox_metrics::query::Status::Retired.as_str(),
    ];
    assert_eq!(ALIAS_TAGS, ["reviving", "paused", "rotating", "retired"]);

    const {
        assert!(sandbox_metrics::Status::Active.accepts_work());
        assert!(sandbox_metrics::Status::Retired.is_terminal());
        assert!(sandbox_metrics::query::Status::Active.accepts_work());
        assert!(sandbox_metrics::query::Status::Retired.is_terminal());
    }

    same(
        sandbox_metrics::Status::transition,
        domain::SandboxStatus::transition,
    );
    same(
        sandbox_metrics::query::Status::transition,
        domain::SandboxStatus::transition,
    );
    same(
        sandbox_metrics::Status::runtime_update_blocked_reason,
        domain::SandboxStatus::runtime_update_blocked_reason,
    );
    same(
        sandbox_metrics::query::Status::runtime_update_blocked_reason,
        domain::SandboxStatus::runtime_update_blocked_reason,
    );
    same(
        sandbox_metrics::Status::as_str,
        domain::SandboxStatus::as_str,
    );
    same(
        sandbox_metrics::query::Status::as_str,
        domain::SandboxStatus::as_str,
    );
    same(sandbox_metrics::Status::name, domain::SandboxStatus::name);
    same(
        sandbox_metrics::query::Status::name,
        domain::SandboxStatus::name,
    );
    same(
        sandbox_metrics::Status::accepts_work,
        domain::SandboxStatus::accepts_work,
    );
    same(
        sandbox_metrics::query::Status::accepts_work,
        domain::SandboxStatus::accepts_work,
    );
    same(
        sandbox_metrics::Status::is_terminal,
        domain::SandboxStatus::is_terminal,
    );
    same(
        sandbox_metrics::query::Status::is_terminal,
        domain::SandboxStatus::is_terminal,
    );

    let mut input = sandbox_metrics::ReportInput::default();
    input.filters.statuses = vec![
        sandbox_metrics::Status::Failed,
        sandbox_metrics::query::Status::Active,
        domain::SandboxStatus::Paused,
        sandbox_metrics::Status::Active,
    ];
    let query = input.validate(1_800_000_000).unwrap();
    let expected_statuses = [
        domain::SandboxStatus::Active,
        domain::SandboxStatus::Paused,
        domain::SandboxStatus::Failed,
    ];
    assert_eq!(query.filters.statuses, expected_statuses);
}

#[test]
fn provisioning_paths_reexport_the_exact_domain_types() {
    use cma_sandbox_domain::{
        execution::ProvisioningExecution,
        inline_workspace::{CreateInlineWorkspace, InlineWorkspaceSource},
    };
    let _: sandbox::ProvisioningExecution = ProvisioningExecution::default();
    let request: sandbox::CreateInlineWorkspace = CreateInlineWorkspace {
        source: InlineWorkspaceSource::Empty,
        name: None,
    };
    let _: sandbox::InlineWorkspaceSource = request.source;
    same(
        sandbox::ProvisioningExecution::validate_successor,
        ProvisioningExecution::validate_successor,
    );
}
