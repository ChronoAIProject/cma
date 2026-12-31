use super::MemberWrite;
use mongodb::bson::{doc, spec::BinarySubtype, Binary};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

struct Output(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn member_write_permit_tripwire_validates_exact_target_member() {
    use crate::store::agent_ownership::admission::MemberAdmission;
    use crate::store::transaction_terminal::{scope_permits_for_test, session_is_admitted_for};

    let bytes = Arc::new(Mutex::new(Vec::new()));
    let output = Arc::clone(&bytes);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .with_writer(move || Output(Arc::clone(&output)))
        .finish();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    let session = doc! { "id": Binary {
        subtype: BinarySubtype::Uuid, bytes: vec![42; 16]
    }};
    tracing::subscriber::with_default(subscriber, || {
        runtime.block_on(async {
            let admission = MemberAdmission::new("member-a".into());
            let deadline = Instant::now() + Duration::from_secs(2);

            let single = admission
                .admit_member("member-a", deadline, "sandbox_checkpoint")
                .await
                .unwrap();
            scope_permits_for_test(session.clone(), &[single], async {
                assert!(session_is_admitted_for(&session, "member-a"));
                assert!(!session_is_admitted_for(&session, "member-b"));
                let _ok =
                    MemberWrite::start("agent_effect", "member-a", None, None, Some(&session));
                assert!(bytes.lock().unwrap().is_empty());
                let _mismatch =
                    MemberWrite::start("agent_effect", "member-b", None, None, Some(&session));
            })
            .await;

            let mismatch_log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
            assert!(mismatch_log.contains("Unadmitted manager member fence write"));
            assert!(mismatch_log.contains("target_member=member-b"));
            bytes.lock().unwrap().clear();

            let sorted = admission
                .admit_members(&["member-b", "member-a"], deadline, "sandbox_checkpoint")
                .await
                .unwrap();
            assert_eq!(sorted.len(), 2);
            assert_eq!(sorted[0].member(), "member-a");
            assert_eq!(sorted[1].member(), "member-b");
            scope_permits_for_test(session.clone(), &sorted, async {
                assert!(session_is_admitted_for(&session, "member-a"));
                assert!(session_is_admitted_for(&session, "member-b"));
                let _a = MemberWrite::start("agent_effect", "member-a", None, None, Some(&session));
                let _b = MemberWrite::start("agent_effect", "member-b", None, None, Some(&session));
            })
            .await;
            assert!(bytes.lock().unwrap().is_empty());
        });
    });
}
