use super::*;

impl HostedContextRefresh {
    /// Reattachment need not replay an already acknowledged native goal snapshot.
    /// Read only the exact retained home, through the existing Pod/boot-fenced
    /// maintenance transport. Unknown schemas and any retained goal defer work.
    // formal: blocked — Inspect only the exact retained native goal in the original runtime. | Provider command, Serde JSON and typed status read | Forward exact observed response fields to the checked receipt and recheck status only after it confirms absence. | hosted::managed_context::transport_goal_admission::tests::actual_bridge_transport_receipt_requires_owned_goal_absence_and_stable_status
    pub(in crate::hosted) async fn transport_goal_absent(
        &self,
        session: &str,
    ) -> crate::Result<()> {
        let before = self.status().await?;
        let home = self.0.path.strip_suffix("/AGENTS.md").ok_or_else(refused)?;
        let command = super::super::RuntimeRecoveryCommand {
            program: "/usr/bin/python3".into(),
            args: vec![
                "-I".into(),
                "-c".into(),
                include_str!("transport_goal.py").into(),
            ],
            input: serde_json::to_vec(&serde_json::json!({
                "home":format!("/home/{home}"), "session":session,
            }))
            .map_err(|_| refused())?,
        };
        let output = self
            .0
            .backend
            .run_recovery_command(&self.0.handle, &command)
            .await?;
        let result: serde_json::Value = serde_json::from_slice(&output).map_err(|_| refused())?;
        let exact = super::goal_receipt_matches(&result, session);
        let unchanged = if exact { Some(self.status().await? == before) } else { None };
        if !cma_sandbox_adapter::hosted_managed_context_policy::managed_goal_stable(exact, unchanged) {
            return Err(refused());
        }
        Ok(())
    }
}

fn refused() -> AdapterError {
    AdapterError::Unsupported("retained native goal state does not permit transport refresh".into())
}
