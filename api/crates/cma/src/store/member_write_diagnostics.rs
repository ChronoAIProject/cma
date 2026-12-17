//! Debug records for writes to the Manager member document and their settlement.
//! A driver session can be reused. Join command intervals in order within
//! each replica and session hash, ending at its next terminal command.
use layer2_core::{agent_ownership::OwnershipToken, diagnostic_context::DiagnosticContext};
use mongodb::{
    bson::{Bson, Document},
    error::{Error, ErrorKind, WriteFailure},
    results::UpdateResult,
};
use sha2::{Digest, Sha256};
use std::{future::IntoFuture, time::Duration};
use tokio::time::Instant;

const TARGET: &str = "cma_member_write";

fn enabled() -> bool {
    tracing::enabled!(target: TARGET, tracing::Level::DEBUG)
}

fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn session_hash(session: &Document) -> Option<String> {
    match session.get("id")? {
        Bson::Binary(id) => Some(hash(&id.bytes)),
        _ => None,
    }
}

pub(crate) fn driver_code(error: &Error) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Command(error) => Some(error.code),
        ErrorKind::Write(WriteFailure::WriteError(error)) => Some(error.code),
        ErrorKind::Write(WriteFailure::WriteConcernError(error)) => Some(error.code),
        _ => None,
    }
}

pub(super) struct MemberWrite(Option<CommandTiming>);

impl MemberWrite {
    pub(super) fn start(
        operation: &'static str,
        member: &str,
        prior_member: Option<&str>,
        owner: Option<&OwnershipToken>,
        session: Option<&Document>,
    ) -> Self {
        if session.is_some_and(|session_id| {
            super::transaction_terminal::session_has_mismatched_member_permit(session_id, member)
        }) {
            tracing::error!(
                target: TARGET,
                operation,
                target_member = %member,
                "Unadmitted manager member fence write"
            );
        }
        let Some(mut timer) = CommandTiming::start(operation, session) else {
            return Self(None);
        };
        if let Some(permit_id) = session
            .and_then(|id| super::transaction_terminal::admitted_permit_id_for_member(id, member))
        {
            timer.set_permit(Some(permit_id));
        }
        let member_sha256 = hash(member);
        let prior_member_sha256 = prior_member.map(hash);
        let agent_sha256 = owner.map(|token| hash(token.agent_id.as_str()));
        let context = DiagnosticContext::current();
        tracing::debug!(target: TARGET, parent: None,
            operation,
            command_id = timer.id,
            member_sha256,
            prior_member_sha256 = prior_member_sha256.as_deref(),
            agent_sha256 = agent_sha256.as_deref(),
            epoch = owner.map(|token| token.epoch),
            session_sha256 = timer.session.as_deref(),
            permit_id = timer.permit_id,
            worker = context.worker,
            phase = context.phase,
            "Manager member write started"
        );
        Self(Some(timer))
    }

    pub(super) async fn observe(
        self,
        write: impl IntoFuture<Output = mongodb::error::Result<UpdateResult>>,
    ) -> mongodb::error::Result<UpdateResult> {
        self.observe_match(write, |result| result.matched_count)
            .await
    }

    pub(super) async fn observe_match<T>(
        mut self,
        write: impl IntoFuture<Output = mongodb::error::Result<T>>,
        matched: impl FnOnce(&T) -> u64,
    ) -> mongodb::error::Result<T> {
        let result = write.await;
        if let Some(timer) = &mut self.0 {
            timer.finish(&result, result.as_ref().ok().map(matched));
        }
        result
    }
}

pub(super) struct CommandTiming {
    id: u64,
    operation: &'static str,
    session: Option<String>,
    permit_id: Option<u64>,
    started: Instant,
    finished: bool,
}

impl CommandTiming {
    pub(super) fn start(operation: &'static str, session: Option<&Document>) -> Option<Self> {
        enabled().then(|| Self {
            id: next_id(),
            operation,
            session: session.and_then(session_hash),
            permit_id: session.and_then(super::transaction_terminal::admitted_permit_id),
            started: Instant::now(),
            finished: false,
        })
    }

    pub(super) fn set_permit(&mut self, permit_id: Option<u64>) {
        self.permit_id = permit_id;
    }

    pub(super) fn deadline(&mut self) {
        self.finished = true;
        self.emit("deadline", None, None, None);
    }

    pub(super) fn finish<T>(&mut self, result: &mongodb::error::Result<T>, matched: Option<u64>) {
        self.finished = true;
        let error = result.as_ref().err();
        let code = error.and_then(driver_code);
        let outcome = match (error, code) {
            (None, _) => "ok",
            (_, Some(112)) => "write_conflict",
            _ => "driver_error",
        };
        self.emit(outcome, code, matched, error);
    }

    fn emit(
        &self,
        outcome: &'static str,
        code: Option<i32>,
        matched: Option<u64>,
        error: Option<&Error>,
    ) {
        tracing::debug!(target: TARGET, parent: None,
            operation = self.operation,
            command_id = self.id,
            session_sha256 = self.session.as_deref(),
            permit_id = self.permit_id,
            elapsed_us = micros(self.started.elapsed()),
            outcome,
            driver_code = code,
            matched,
            transient_transaction = error.map(|error| error.contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR)),
            unknown_commit = error.map(|error| error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)),
            "Manager MongoDB operation finished"
        );
    }
}

impl Drop for CommandTiming {
    fn drop(&mut self) {
        if !self.finished {
            self.emit("cancelled", None, None, None);
        }
    }
}

pub(super) fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

pub(super) struct AdmissionTiming {
    pub(super) id: u64,
    member: String,
    operation: &'static str,
    enqueued: Instant,
    deadline: Instant,
    acquired: Option<Instant>,
}

impl AdmissionTiming {
    pub(super) fn start(
        member: &str,
        operation: &'static str,
        enqueued: Instant,
        deadline: Instant,
    ) -> Option<Self> {
        enabled().then(|| Self {
            id: next_id(),
            member: hash(member),
            operation,
            enqueued,
            deadline,
            acquired: None,
        })
    }

    pub(super) fn acquired(&mut self, now: Instant) {
        self.acquired = Some(now);
    }
}

impl Drop for AdmissionTiming {
    fn drop(&mut self) {
        let now = Instant::now();
        let outcome = match self.acquired {
            Some(_) => "released",
            None if now >= self.deadline => "queue_deadline",
            None => "queue_cancelled",
        };
        tracing::debug!(target: TARGET, parent: None,
            operation = self.operation,
            permit_id = self.id,
            member_sha256 = self.member,
            outcome,
            queue_wait_us = micros(self.acquired.unwrap_or(now) - self.enqueued),
            permit_hold_us = self.acquired.map(|at| micros(now - at)),
            "Manager member admission finished"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{doc, spec::BinarySubtype, Binary};
    use std::sync::{Arc, Mutex};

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
    fn member_write_diagnostics_distinguish_queue_expiry_and_write_conflict() {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&bytes);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || Output(Arc::clone(&output)))
            .finish();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        tracing::subscriber::with_default(subscriber, || {
            runtime.block_on(async {
                let now = Instant::now();
                let queue = AdmissionTiming::start(
                    "fixture-member",
                    "renew",
                    now,
                    now + Duration::from_millis(4),
                );
                tokio::time::advance(Duration::from_millis(4)).await;
                drop(queue);

                let mut permit = AdmissionTiming::start(
                    "fixture-member",
                    "renew",
                    Instant::now(),
                    Instant::now() + Duration::from_secs(1),
                )
                .unwrap();
                permit.acquired(Instant::now());
                tokio::time::advance(Duration::from_millis(3)).await;
                drop(permit);

                let session = doc! { "id": Binary {
                    subtype: BinarySubtype::Uuid, bytes: vec![31; 16]
                }};
                let trace = MemberWrite::start(
                    "acquire",
                    "fixture-member",
                    Some("fixture-prior-member"),
                    None,
                    Some(&session),
                );
                let error: mongodb::error::CommandError =
                    mongodb::bson::deserialize_from_document(doc! {
                        "code": 112, "codeName": "WriteConflict", "errmsg": "fixture-error-details"
                    })
                    .unwrap();
                let result = trace
                    .observe(std::future::ready(Err(ErrorKind::Command(error).into())))
                    .await;
                assert!(result.is_err());
            });
        });
        let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert!(log.contains("outcome=\"queue_deadline\" queue_wait_us=4000"));
        assert!(log.contains("permit_hold_us=3000"));
        assert!(log.contains("operation=\"acquire\""));
        assert!(log.contains(&format!(
            "prior_member_sha256=\"{}\"",
            hash("fixture-prior-member")
        )));
        assert!(log.contains("outcome=\"write_conflict\" driver_code=112"));
        assert!(!log.contains("fixture-member"));
        assert!(!log.contains("fixture-prior-member"));
        assert!(!log.contains("fixture-error-details"));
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
                    let _a =
                        MemberWrite::start("agent_effect", "member-a", None, None, Some(&session));
                    let _b =
                        MemberWrite::start("agent_effect", "member-b", None, None, Some(&session));
                })
                .await;
                assert!(bytes.lock().unwrap().is_empty());
            });
        });
    }
}
