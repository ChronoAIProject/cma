use super::*;
use crate::ingress_budget::{
    diagnostic::make, AdmissionRefusal, AdmittedConversationChannel,
    AdmittedConversationInputSender, DeliveryObservation, IngressClass, IngressOwnershipPolicy,
    ReservationBundle, SharedOwned,
};

pub(super) trait Mode {
    type Input: Send;
    type Channel: Send;
    type Handle: Clone + std::ops::Deref<Target = Bridge> + Send + Sync + 'static;

    fn own(
        bridge: Bridge,
        policy: Option<&IngressOwnershipPolicy>,
    ) -> Result<Self::Handle, AdmissionRefusal>;

    fn input(
        bridge: &Self::Handle,
        updates: &UpdateRelay,
    ) -> impl std::future::Future<Output = crate::Result<Self::Input>> + Send;

    fn finish(
        input: Self::Input,
        identity: String,
        storage: Option<ReservationBundle>,
        restored_choices: cma_sandbox_contract::RetainedChoiceRestore,
    ) -> crate::Result<Self::Channel>;
}

pub(super) struct Legacy;

impl Mode for Legacy {
    type Input = ConversationInputSender;
    type Channel = ConversationChannel;
    type Handle = Arc<Bridge>;

    // formal: no decision — Put the original legacy bridge into its one shared transport handle.
    fn own(
        bridge: Bridge,
        _policy: Option<&IngressOwnershipPolicy>,
    ) -> Result<Self::Handle, AdmissionRefusal> {
        Ok(Arc::new(bridge))
    }

    // formal: blocked — Submit each legacy input to the bridge paired with its original relay. | Tokio input sender and mutable socket | Clone the same two live owners into the bounded writer and preserve its existing capacity. | hosted::live::acp::ingress::compatibility_tests::independent_legacy_flags_preserve_rpc_errors_receipts_and_ack_order
    async fn input(bridge: &Arc<Bridge>, updates: &UpdateRelay) -> crate::Result<Self::Input> {
        let writer = Arc::clone(bridge);
        let writer_updates = updates.clone();
        Ok(ConversationInputSender::spawn(INPUT_BUFFER, move |input| {
            let writer = Arc::clone(&writer);
            let updates = writer_updates.clone();
            async move { writer.drive(input, &updates).await }
        })
        .with_settings_support(bridge.clone()))
    }

    // formal: no decision — Carry the existing input and owned conversation ID into the legacy channel fields.
    fn finish(
        input: Self::Input,
        identity: String,
        _storage: Option<ReservationBundle>,
        restored_choices: cma_sandbox_contract::RetainedChoiceRestore,
    ) -> crate::Result<Self::Channel> {
        Ok(ConversationChannel {
            input: input.with_restored_choices(restored_choices),
            conversation_id: Some(identity),
        })
    }
}

pub(super) struct Admitted;

impl Mode for Admitted {
    type Input = AdmittedConversationInputSender;
    type Channel = AdmittedConversationChannel;
    type Handle = SharedOwned<Bridge>;

    // formal: blocked — Keep the shared bridge bound to its admitted attachment. | Shared allocation and ingress ownership | Refuse absent or foreign budget roots before reserving the actual Bridge allocation. Charge through the final owner. | hosted::live::acp::channel::owner_tests::outer_bridge_custody_survives_clone_and_releases_on_unwind
    fn own(
        bridge: Bridge,
        policy: Option<&IngressOwnershipPolicy>,
    ) -> Result<Self::Handle, AdmissionRefusal> {
        use crate::ingress_budget::{sizing, AllocationPlan};
        let policy = policy.ok_or(AdmissionRefusal::InvalidPlan {
            phase: "admitted bridge ownership",
        })?;
        if bridge
            .ingress
            .as_ref()
            .is_none_or(|owner| !owner.shares_root(policy))
        {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "admitted bridge ownership",
            });
        }
        Ok(policy
            .admit(
                IngressClass::Data,
                AllocationPlan::checked(
                    "shared bridge allocation",
                    &[sizing::shared_owner_bytes::<Bridge>()],
                )?,
            )?
            .initialize(|| bridge))
    }

    // formal: blocked — Dispatch each admitted input with its original control or data credits. | Admitted channel storage, observer and Tokio input receiver | Derive control from acp_open_channel::control on the received value and keep the claimed operation storage alive through drive_admitted. | hosted::live::acp::ingress::error_tests::admitted_writer_returns_owned_bridge_failure_without_runtime_effects
    async fn input(bridge: &Self::Handle, updates: &UpdateRelay) -> crate::Result<Self::Input> {
        let policy = bridge.ingress.clone().ok_or_else(|| {
            make(
                AdapterError::Rejected,
                format_args!("admitted channel requires an ownership policy"),
            )
        })?;
        let (input, receiver) =
            AdmittedConversationInputSender::channel(INPUT_BUFFER, policy.clone())?;
        let input = input
            .with_observation(DeliveryObservation::from_watches(
                bridge.output_observation().await,
                Some(bridge.retained_history_deadline.observe()),
            ))?
            .with_owned_settings_support(bridge.clone())?;
        let writer = bridge.clone();
        let writer_updates = updates.clone();
        tokio::spawn(receiver.run(move |input| {
            let writer = writer.clone();
            let updates = writer_updates.clone();
            let policy = policy.clone();
            async move {
                let class = if crate::acp_open_channel::control(&input) {
                    IngressClass::Control
                } else {
                    IngressClass::Data
                };
                input
                    .map(|input| async move { writer.drive_admitted(input, &updates).await })
                    .resolve_source_result(&policy, class)
                    .await
                    .map(|_| ())
            }
        }));
        Ok(input)
    }

    // formal: blocked — Publish only a channel with retained identity storage. | Reservation bundle and admitted input sender | Refuse absent storage before channel construction. Transfer the exact identity and reservation together. | hosted::live::acp::ingress::startup_tests::admitted_open_preserves_ready_startup_order_and_commit_before_ack
    fn finish(
        input: Self::Input,
        identity: String,
        storage: Option<ReservationBundle>,
        restored_choices: cma_sandbox_contract::RetainedChoiceRestore,
    ) -> crate::Result<Self::Channel> {
        let storage = storage.ok_or_else(|| {
            make(
                AdapterError::Rejected,
                format_args!("admitted identity requires allocation custody"),
            )
        })?;
        AdmittedConversationChannel::new(
            input.with_restored_choices(restored_choices),
            storage.initialize(|| identity),
        )
        .map_err(Into::into)
    }
}

#[cfg(test)]
#[path = "acp_open_owner_tests.rs"]
mod owner_tests;
