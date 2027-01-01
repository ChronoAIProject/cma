//! Keep the borrowed goal inputs and the checked allocation estimate together.

#[derive(serde::Serialize)]
struct GoalRequest<'a> {
    home: &'a str,
    session: &'a str,
}

pub struct GoalInput<'a> {
    home: &'a str,
    session: &'a str,
    home_bytes: usize,
    input_bytes: usize,
}

impl<'a> GoalInput<'a> {
    // formal: blocked — Strip only the instructions suffix and bind the exact original session. | UTF-8 path and checked layout | Reserve the re-prefixed Home and six bytes per possible JSON escape, with its fixed framing. | managed_context_relocation::goal_checks_require_the_original_home_and_exact_receipt
    pub fn new(path: &'a str, session: &'a str) -> Option<Self> {
        let home = path.strip_suffix("/AGENTS.md")?;
        let (home_bytes, input_bytes) =
            super::relocation_policy::goal_input_capacity(home.len(), session.len())?;
        Some(Self {
            home,
            session,
            home_bytes,
            input_bytes,
        })
    }

    // formal: no decision — Return the two sizes calculated from the original input.
    pub fn reserved_bytes(&self) -> (usize, usize) {
        (self.home_bytes, self.input_bytes)
    }

    // formal: blocked — Write the original field order into the admitted buffer. | Serde JSON | Use the same Home and session that established the size. | managed_context_relocation::goal_checks_require_the_original_home_and_exact_receipt
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut full_home = String::with_capacity(self.home_bytes);
        full_home.push_str("/home/");
        full_home.push_str(self.home);
        let mut input = Vec::with_capacity(self.input_bytes);
        serde_json::to_writer(
            &mut input,
            &GoalRequest {
                home: &full_home,
                session: self.session,
            },
        )?;
        Ok(input)
    }

    // formal: blocked — Render the fixed goal script only after the original admitted input encoding. | Serde JSON | Retain the exact field order, allocation and original script. | hosted::managed_context::transport_goal::tests::goal_commands_keep_the_original_pinned_script_and_input
    pub fn command_in_scope(&self, scope: &cma_sandbox_contract::ingress_budget::IngressWorkScope) -> Result<cma_sandbox_contract::ingress_budget::OwnedWork<crate::hosted::RuntimeRecoveryCommand>, serde_json::Error> {
        let input = self.encode()?;
        Ok(scope.initialize_owned(|| crate::hosted::RuntimeRecoveryCommand::python_script(super::transport_goal::GOAL_SCRIPT, input)))
    }

}
