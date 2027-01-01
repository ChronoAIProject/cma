#[cfg(test)]
mod tests {
    use super::super::{admission::MemberAdmission, MongoAgentOwnership};
    use tokio::time::Instant;
    use std::{sync::Arc, time::Duration};

    /// A store whose client never connects, since the gate asks no server.
    async fn store(local: Option<&str>) -> MongoAgentOwnership {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
            .await
            .unwrap();
        let mut store =
            MongoAgentOwnership::from_database(&client, client.database("fixture"), false);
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
