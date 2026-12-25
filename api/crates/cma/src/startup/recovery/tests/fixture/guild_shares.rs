//! Guild share prerequisites for the full-startup tests.
use super::*;

impl Fixture {
    pub(in crate::startup::recovery) async fn prepare_guild_share_schema(&self) {
        crate::store::prepare_guild_shares_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_guild_launch_schema(&self) {
        crate::store::prepare_guild_launch_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_guild_launch_mark_schema(&self) {
        crate::store::prepare_guild_launch_marks_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_account_notice_schema(&self) {
        crate::store::prepare_account_notices_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_guild_event_schema(&self) {
        crate::store::prepare_guild_events_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_guild_registration_schema(&self) {
        crate::store::prepare_guild_registrations_for_test(&self.db).await;
    }

    pub(in crate::startup::recovery) async fn prepare_guild_run_schema(&self) {
        crate::store::prepare_guild_runs_for_test(&self.db).await;
    }

    /// A runtime credential whose role was never granted the Guild share
    /// collection. Every other grant matches the generated runtime role.
    pub(in crate::startup::recovery) async fn uri_without_guild_share_authority(&self) -> String {
        let source = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let mut role = generation::tests::test_runtime_role(self.db.name(), false);
        role.insert("createRole", "fixture_runtime_without_guild_shares");
        let grants = role.get_array_mut("privileges").unwrap();
        let granted = grants.len();
        grants.retain(|grant| {
            grant
                .as_document()
                .and_then(|grant| grant.get_document("resource").ok())
                .and_then(|resource| resource.get_str("collection").ok())
                != Some(crate::store::guild_shares::COLLECTION)
        });
        assert_eq!(grants.len() + 1, granted);
        let mut uri = fixture_user(&self.db, &source, "fixture_without_guild_shares", role).await;
        uri.query_pairs_mut().append_pair("appName", profile::APP);
        uri.to_string()
    }
}
