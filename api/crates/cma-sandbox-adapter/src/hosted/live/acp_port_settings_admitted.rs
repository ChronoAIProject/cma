use super::Bridge;
use crate::ingress_budget::{
    AdmissionRefusal, AdmittedConversationSettingsSupport, AdmittedError, AdmittedOperation,
    AllocationPlan, IngressClass, IngressOwnershipPolicy,
};
use crate::acp_evidence as rules;

impl AdmittedConversationSettingsSupport for Bridge {
    // formal: blocked — Require the current bridge to own the entire settings query root. | Shared admission policy identity | A missing owner or an unrelated attachment fails before any operation is admitted. | hosted::live::acp::ingress::settings_tests::foreign_policy_cannot_query_the_bridge
    fn belongs_to(&self, policy: &IngressOwnershipPolicy) -> bool {
        self.ingress
            .as_ref()
            .is_some_and(|owner| owner.shares_root(policy))
    }

    // formal: blocked — Check the live attachment's deferred permission under its original query root. | Tokio permission lock and admitted operation | Reject foreign roots and sibling attachments before observing the permission. The operation carries only the current bool. | hosted::live::acp::ingress::settings_tests::attach_permission_observation_is_rooted_and_tracks_the_live_deferral
    fn attach_permission_open(
        &self,
        policy: &IngressOwnershipPolicy,
    ) -> Result<Option<AdmittedOperation<'_, bool>>, AdmittedError> {
        let refusal = AdmissionRefusal::InvalidPlan {
            phase: "attach permission observation ownership",
        };
        let owner = self.ingress.as_ref().ok_or(refusal)?;
        // The future is still unpolled. Its admitted storage witnesses the
        // original bridge attachment, even when two senders share one root.
        let operation = AdmittedOperation::new(
            owner,
            IngressClass::Data,
            AllocationPlan::checked("attach permission observation", &[0])?,
            |_| async { Ok(self.deferred_attach_permission().await.is_some()) },
        )?;
        if !operation.shares_custody_domain(policy) {
            return Err(refusal.into());
        }
        Ok(Some(operation))
    }

    // formal: blocked — Run the original support probe under data admission. | Admitted operation and retained capability cache | Validate the query root first, then observe the cached or live capability without allocating a second reply owner. | hosted::live::acp::ingress::settings_tests::instruction_query_preserves_reply_validation_and_cached_result
    fn system_prompt_supported(
        &self,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, bool>, AdmittedError> {
        self.settings_query_policy(policy)?;
        AdmittedOperation::new(
            policy,
            IngressClass::Data,
            // Request preparation, correlation and reply parsing each admit
            // their own storage. This query's only other result is a bool.
            AllocationPlan::checked("instruction support query", &[0])?,
            |_| async { Ok(self.instructions_supported().await) },
        )
    }

    // formal: blocked — Observe local readiness without contacting the managed source. | Admitted operation and owned session copy | Reserve the maximum admitted session size before copying, and preserve the original local readiness predicate. | hosted::live::acp::ingress::settings_tests::local_readiness_retains_existing_negative_only_evidence_without_source_io
    fn managed_context_may_be_ready(
        &self,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, bool>, AdmittedError> {
        self.settings_query_policy(policy)?;
        AdmittedOperation::new(
            policy,
            IngressClass::Data,
            // context_readiness_session copies the validated active identity
            // once; its String allocation cannot exceed the accepted limit.
            AllocationPlan::checked(
                "local context readiness query",
                &[crate::hosted::live::acp_session_identity::MAX_BYTES],
            )?,
            |_| async { Ok(self.context_readiness_session().await.is_some()) },
        )
    }

    // formal: blocked — Use the ordinary receipt route for the exact operation sequence. | Bounded receipt future and admitted context binding | Preserve the caller sequence and policy with transport set to false. | hosted::live::acp::ingress::settings_tests::receipt_query_uses_the_admitted_source_only_after_local_readiness
    fn managed_context_receipt(
        &self,
        sequence: u64,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, Option<String>>, AdmittedError> {
        self.context_receipt_query(sequence, false, policy)
    }

    // formal: blocked — Bind the transport receipt to the original operation and transport observation. | Admitted transport and goal source | Preserve the caller sequence and policy with transport set to true. Never bypass a locally unsafe goal. | hosted::live::acp::ingress::settings_tests::receipt_query_uses_the_admitted_source_only_after_local_readiness
    fn managed_transport_receipt(
        &self,
        sequence: u64,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, Option<String>>, AdmittedError> {
        self.context_receipt_query(sequence, true, policy)
    }
}

impl Bridge {
    // formal: blocked — Read the receipt only after the exact active conversation can accept it. | Admitted operation, session lock and managed source IO | Keep zero sequence and busy checks before lookup. Consult goal_safe on the observed goal, use admitted evidence only and retain the same session through receipt resolution. | hosted::live::acp::ingress::settings_tests::receipt_query_refuses_an_unsupported_source_without_legacy_io
    fn context_receipt_query(
        &self,
        sequence: u64,
        transport: bool,
        policy: &IngressOwnershipPolicy,
    ) -> Result<AdmittedOperation<'_, Option<String>>, AdmittedError> {
        self.settings_query_policy(policy)?;
        let owned_policy = policy.clone();
        AdmittedOperation::from_owned(
            policy,
            IngressClass::Data,
            AllocationPlan::checked(
                "context receipt session copy",
                &[crate::hosted::live::acp_session_identity::MAX_BYTES],
            )?,
            move |scope| async move {
                let policy = owned_policy;
                let session = scope
                    .initialize_owned(|| async { Ok(self.session().await.ok()) })
                    .resolve_admitted_result(&policy, IngressClass::Data)
                    .await?;
                let Some(session) = session.as_deref() else {
                    return Ok(scope.initialize_owned(|| None));
                };
                if sequence == 0
                    || !rules::permission_transport(sequence, self.context_busy().await)
                {
                    return Ok(scope.initialize_owned(|| None));
                }
                let Some(binding) = &self.context_refresh else {
                    return Ok(scope.initialize_owned(|| None));
                };
                let observed = self
                    .context_goal
                    .lock()
                    .await
                    .as_ref()
                    .map(|goal| goal.is_safe_for(session));
                if !crate::acp_settings_admitted::goal_safe(
                    observed,
                    transport,
                    async || {
                        let absent = binding.transport_goal_absent_admitted(session, &policy)?;
                        Ok::<_, AdmittedError>(*absent.await?)
                    },
                )
                .await?
                {
                    return Ok(scope.initialize_owned(|| None));
                }
                let receipt = binding.readiness_receipt_admitted(session, sequence, &policy)?;
                receipt.await
            },
        )
    }

    // formal: blocked — Reject an unrelated query policy at the settings boundary. | Ingress policy identity and typed admission refusal | Inspect the exact attachment root before creating any asynchronous query or starting provider work. | hosted::live::acp::ingress::settings_tests::foreign_policy_cannot_query_the_bridge
    fn settings_query_policy(&self, policy: &IngressOwnershipPolicy) -> Result<(), AdmittedError> {
        if !AdmittedConversationSettingsSupport::belongs_to(self, policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "bridge settings query ownership",
            }
            .into());
        }
        Ok(())
    }
}
