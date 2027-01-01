//! Ask the local admission on behalf of the ownership store.

use super::admission::{
    admit_write, admit_writes, is_local_member, uses_admission, MemberAdmission, MemberPermit,
};
use super::MongoAgentOwnership;
use tokio::time::{error::Elapsed, Instant};

impl MongoAgentOwnership {
    // formal: no decision — Borrow the configured admission.
    pub(crate) fn member_admission(&self) -> Option<&MemberAdmission> {
        self.admission.as_deref()
    }

    // formal: no decision — Borrow the admitted member's name.
    pub(crate) fn admitted_member(&self) -> Option<&str> {
        self.member_admission().map(MemberAdmission::member)
    }

    // formal: blocked — Ask member_needs_permit whether a write waits for a local permit. | cma-operation-runner | The rule is proved there and only called here. | store::agent_ownership::member_gate::tests::only_a_named_member_waits_once_the_gate_is_on
    pub(crate) fn uses_member_admission(&self, member: &str) -> bool {
        uses_admission(self.member_admission(), member)
    }

    // formal: blocked — Ask member_is_local whether the member is this process's own. | cma-operation-runner | The rule is proved there and only called here. | store::agent_ownership::member_gate::tests::only_a_named_member_waits_once_the_gate_is_on
    pub(super) fn local_effect(&self, member: &str) -> bool {
        is_local_member(self.member_admission(), member)
    }

    // formal: blocked — Wait for the member's permit when member_needs_permit asks for one. | cma-operation-runner | The rule is proved there, the queue waits on its own tasks. | store::agent_ownership::member_gate::tests::a_second_writer_waits_for_the_permit_of_the_first
    pub(crate) async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, Elapsed> {
        admit_write(self.member_admission(), member, deadline, operation).await
    }

    // formal: blocked — Wait for the permit of every named member. | cma-operation-runner | The rule is proved there, the queue waits on its own tasks. | store::agent_ownership::member_gate::tests::a_second_writer_waits_for_the_permit_of_the_first
    pub(crate) async fn admit_member_writes(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, Elapsed> {
        admit_writes(self.member_admission(), members, deadline, operation).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Duration};

    /// A store whose client never connects, since the gate asks no server.
    async fn store(local: Option<&str>) -> MongoAgentOwnership {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
            .await
            .unwrap();
        let mut store = MongoAgentOwnership::handles(&client, "fixture");
        store.admission = local.map(|member| Arc::new(MemberAdmission::new(member.into())));
        store
    }

    #[tokio::test]
    async fn only_a_named_member_waits_once_the_gate_is_on() {
        let off = store(None).await;
        let on = store(Some("local")).await;
        for (member, waits, local) in [
            ("local", true, true),
            ("peer", true, false),
            ("", false, false),
        ] {
            assert_eq!(on.uses_member_admission(member), waits);
            assert_eq!(on.local_effect(member), local);
            assert!(!off.uses_member_admission(member));
            assert!(!off.local_effect(member));
        }
        assert_eq!(on.admitted_member(), Some("local"));
        assert_eq!(off.admitted_member(), None);
    }

    #[tokio::test]
    async fn a_second_writer_waits_for_the_permit_of_the_first() {
        let on = store(Some("local")).await;
        let soon = || Instant::now() + Duration::from_millis(30);
        let held = on
            .admit_member_write("peer", soon(), "renew")
            .await
            .unwrap();
        assert_eq!(held.as_ref().map(|permit| permit.member()), Some("peer"));
        assert!(on
            .admit_member_write("peer", soon(), "renew")
            .await
            .is_err());
        assert!(on
            .admit_member_writes(&["local", "peer"], soon(), "renew")
            .await
            .is_err());
        drop(held);
        let both = on
            .admit_member_writes(&["peer", "", "local"], soon(), "renew")
            .await
            .unwrap();
        assert_eq!(
            both.iter()
                .map(|permit| permit.member())
                .collect::<Vec<_>>(),
            ["local", "peer"]
        );
        // Another handle on the same store shares the gate.
        let other = on.with_client(&on.client);
        assert!(other
            .admit_member_write("local", soon(), "renew")
            .await
            .is_err());
        assert!(other
            .admit_member_write("", soon(), "renew")
            .await
            .unwrap()
            .is_none());
        let off = store(None).await;
        assert!(off
            .admit_member_write("peer", soon(), "renew")
            .await
            .unwrap()
            .is_none());
        assert!(off
            .admit_member_writes(&["peer"], soon(), "renew")
            .await
            .unwrap()
            .is_empty());
    }
}
