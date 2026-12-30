use layer2_core::sandbox::home_backup::{
    HomeBackup, HomeBackupDeletionObservation, HomeBackupDeletionStore, HomeBackupError,
};

pub(super) struct Fixture;

#[async_trait::async_trait]
impl HomeBackupDeletionStore for Fixture {
    async fn claim_expiry(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<Option<HomeBackup>, HomeBackupError> {
        panic!("disabled worker claimed new expiry")
    }

    async fn claim_expiring(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<Option<HomeBackup>, HomeBackupError> {
        panic!("disabled worker attempted recovery without a provider")
    }

    async fn claim_erasure(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        panic!("disabled worker claimed erasure")
    }

    async fn save_deletion(
        &self,
        _: &HomeBackup,
        _: &HomeBackupDeletionObservation,
        _: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        panic!("disabled worker saved deletion")
    }
}
