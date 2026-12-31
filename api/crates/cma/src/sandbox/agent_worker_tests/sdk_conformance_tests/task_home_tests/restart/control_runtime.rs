use super::*;

pub(super) fn assert_control_runtime(observed: &RuntimeIdentity, sandbox: &Sandbox) {
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(observed.sandbox_id, sandbox.id.as_str());
    assert_eq!(observed.boot_id, runtime.boot_id.as_deref().unwrap());
    assert_eq!(observed.generation, runtime.provision_generation.unwrap());
    assert_eq!(observed.home_identity, home.identity().unwrap());
}

impl RestartedSession {
    pub(super) fn record_attach_settings(
        &mut self,
        retained: Option<layer3_adapter::RetainedAgentSettings>,
    ) {
        self.attached_permission = retained.as_ref().map(|settings| settings.permission);
        if let Some(settings) = retained.filter(|settings| settings.reopened_before_attach) {
            if let Some(model) = settings.model {
                self.resent_settings
                    .lock()
                    .unwrap()
                    .push(ConversationInput::Configure {
                        model,
                        system_prompt: settings.restart_instructions,
                        reasoning_effort: settings.reasoning_effort,
                        permission: settings.permission,
                    });
            }
        }
    }
}
