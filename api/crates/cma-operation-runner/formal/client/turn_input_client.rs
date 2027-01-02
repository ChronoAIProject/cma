use cma_operation_runner::fenced_timeout::turn_input_rules::*;
use vstd::prelude::*;

type Permission = TurnInputPermission<u8>;
type SeenInput = TurnInputObservation<u8, u16, u32, u64, u128>;
type Action = TurnInputAction<u8, u16, u32, u64, u128>;
type SeenAgent = TurnOwnedObservation<u8, u16, u32, u64>;
type AgentAction = TurnOwnedAction<u8, u16, u32, u64>;

verus! {

pub fn check_turn_authority_source(settings: Option<u8>, execution: Option<u16>) {
    let choice = turn_authority_source(settings, execution);
    let ghost original = if settings is Some {
        TurnAuthoritySource::Settings(settings->0)
    } else if execution is Some {
        TurnAuthoritySource::Execution(execution->0)
    } else {
        TurnAuthoritySource::Personal
    };
    assert(choice == original); // checks turn_authority_source_rule with turn_input_client::check_turn_authority_source in fenced_timeout::turn_input::settings_authority_precedes_execution_and_personal
}

pub fn check_turn_input_permission(
    subject: &str, caller: &str, held: &[u32], grants: &[u32], error: u8, allowed: bool,
) {
    let settings = turn_input_permission::<u8>(TurnInputAuthority::SettingsCaller(
        TurnInputCaller { subject, grants: held }, TurnInputCaller { subject: caller, grants },
    ));
    let execution = turn_input_permission::<u8>(TurnInputAuthority::ExecutionCaller(
        TurnInputCaller { subject, grants: held }, TurnInputCaller { subject: caller, grants },
    ));
    let stale_settings = turn_input_permission(TurnInputAuthority::SettingsFence(Err(error)));
    let current_settings = turn_input_permission::<u8>(TurnInputAuthority::SettingsFence(Ok(())));
    let execution_fence = turn_input_permission::<u8>(TurnInputAuthority::ExecutionFence(allowed));
    let personal = turn_input_permission::<u8>(TurnInputAuthority::Personal(allowed));
    let ghost same = subject@ == caller@
        && held@.len() == grants@.len()
        && forall |i: int| 0 <= i < held@.len() ==> #[trigger] held@[i] == grants@[i];
    let ghost exact = {
        &&& settings == if same { Permission::CheckSettings } else { Permission::Forbidden }
        &&& execution == if same { Permission::CheckExecution } else { Permission::Forbidden }
        &&& stale_settings == Permission::SettingsError(error)
        &&& current_settings == Permission::Accept
        &&& execution_fence == if allowed { Permission::Accept } else { Permission::Forbidden }
        &&& personal == execution_fence
    };
    assert(exact); // checks turn_input_permission_rule with turn_input_client::check_turn_input_permission in fenced_timeout::turn_input::authority_keeps_every_grant_and_the_original_settings_error
}

pub fn check_turn_input_route(
    external: bool, durable: bool, held: bool, task: Option<u32>, order: TurnInputOrder,
    input: u8, metadata: u16, error: u128, text: String, approval: String, decision: u64,
) {
    let entry = turn_input_route(SeenInput::Entry { external_event: external, durable_execution: durable });
    let canonical = turn_input_route(SeenInput::Canonical {
        command: Ok(TurnCanonicalInput::Message(input, order, metadata, task)), held,
    });
    let bad_canonical = turn_input_route(SeenInput::Canonical { command: Err(error), held });
    let bad_text = turn_input_route(SeenInput::MessageText { text: Err(error), order, metadata, task });
    let runtime_text = text.clone();
    let ghost original_text = text;
    let selected = turn_input_route(SeenInput::MessageText { text: Ok(text), order, metadata, task });
    let steer = turn_input_route(SeenInput::Canonical { command: Ok(TurnCanonicalInput::Steer(input)), held });
    let ghost original_steer = runtime_text;
    let steer_text = turn_input_route(SeenInput::SteerText(Ok(runtime_text)));
    let steer_error = turn_input_route(SeenInput::SteerText(Err(error)));
    let interrupt = turn_input_route(SeenInput::Canonical { command: Ok(TurnCanonicalInput::Interrupt), held });
    let ghost original_approval = approval;
    let answer = turn_input_route(SeenInput::Canonical {
        command: Ok(TurnCanonicalInput::Approval(approval, decision)), held,
    });
    let ghost exact = {
        &&& entry == if external && !durable { Action::ExternalRequiresExecution } else { Action::Canonicalize }
        &&& canonical == if task is Some && !held { Action::TaskRequiresClaim }
            else { Action::ReadMessageText(input, order, metadata, task) }
        &&& bad_canonical == Action::Error(error)
        &&& bad_text == Action::Error(error)
        &&& selected == match order {
            TurnInputOrder::Linear(sequence) => Action::Linear(original_text, sequence, metadata, task),
            TurnInputOrder::Conditional(_) => Action::ConditionalRequiresAdmission,
            _ => Action::Message(original_text, metadata, task),
        }
        &&& steer == Action::ReadSteerText(input)
        &&& original_steer@ == original_text@
        &&& steer_text == Action::Steer(original_steer)
        &&& steer_error == Action::Error(error)
        &&& interrupt == Action::Interrupt
        &&& answer == Action::Approval(original_approval, decision)
    };
    assert(exact); // checks turn_input_route_rule with turn_input_client::check_turn_input_route in fenced_timeout::turn_input::input_routes_keep_original_payloads_and_refusal_order
}

pub fn check_turn_owned_agent(
    requested: &str, id: String, stopping: bool, status: u32, agent: u8, parent: u16,
    allowed: bool, error: u64,
) {
    let ghost identity = TurnAgentIdentity { id, stopping, status };
    let read_error = turn_owned_agent(requested, SeenAgent::Scoped(Err(error)));
    let missing = turn_owned_agent(requested, SeenAgent::Scoped(Ok((None, parent))));
    let scoped_id = id.clone();
    let scoped = turn_owned_agent(requested, SeenAgent::Scoped(Ok((
        Some((TurnAgentIdentity { id: scoped_id, stopping, status }, agent)), parent,
    ))));
    let personal_id = id.clone();
    let ghost personal_identity = TurnAgentIdentity { id: personal_id, stopping, status };
    let personal_read = turn_owned_agent(requested, SeenAgent::Personal(Ok(Some((
        TurnAgentIdentity { id: personal_id, stopping, status }, agent,
    )))));
    let personal = turn_owned_agent(requested, SeenAgent::PersonalAccess {
        identity: TurnAgentIdentity { id, stopping, status }, agent, allowed,
    });
    let ghost same_id = identity.id@ == requested@;
    let ghost exact = {
        &&& read_error == AgentAction::Refused(TurnOwnedRefusal::Read(error))
        &&& missing == AgentAction::Refused(TurnOwnedRefusal::NotFound)
        &&& scoped == if !same_id {
            AgentAction::Refused(TurnOwnedRefusal::NotFound)
        } else if stopping {
            AgentAction::Refused(TurnOwnedRefusal::Stopping(status))
        } else {
            AgentAction::Ready(agent, Some(parent))
        }
        &&& personal_read == if same_id { AgentAction::CheckPersonal(personal_identity, agent) }
            else { AgentAction::Refused(TurnOwnedRefusal::NotFound) }
        &&& personal == if !(same_id && allowed) {
            AgentAction::Refused(TurnOwnedRefusal::NotFound)
        } else if stopping {
            AgentAction::Refused(TurnOwnedRefusal::Stopping(status))
        } else {
            AgentAction::Ready(agent, None)
        }
    };
    assert(exact); // checks turn_owned_agent_rule with turn_input_client::check_turn_owned_agent in fenced_timeout::turn_input::owned_agent_checks_identity_before_personal_access_and_stop
}

}
