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
    use cma_am_mongo_primitives::transactions::{
        commit_with, is_confirmed_body_retry, is_duplicate_key, is_transient, CommitFailure,
        CommitOperation, CommitResolution,
    };
    use mongodb::{
        bson::{self, deserialize_from_document, doc, spec::BinarySubtype, Binary},
        error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    };
    use std::collections::VecDeque;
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

    fn command_error(code: i32) -> Error {
        let command = bson::deserialize_from_document(doc! {
            "code": code, "codeName": "Synthetic", "errmsg": "fixture",
        })
        .unwrap();
        Error::from(ErrorKind::Command(command))
    }

    fn write_error(code: i32) -> Error {
        let write = bson::deserialize_from_document(doc! {
            "code": code, "codeName": "Synthetic", "errmsg": "fixture",
        })
        .unwrap();
        Error::from(ErrorKind::Write(WriteFailure::WriteError(write)))
    }

    fn concern_error(code: i32, labels: &[&str]) -> Error {
        let concern = bson::deserialize_from_document(doc! {
            "code": code, "codeName": "Synthetic", "errmsg": "fixture", "errorLabels": labels,
        })
        .unwrap();
        Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
    }

    #[test]
    fn driver_codes_keep_error_kind() {
        for code in [-11_000, 0, 10_999, 11_000, 11_001, 112] {
            for error in [command_error(code), write_error(code)] {
                assert_eq!(driver_code(&error), Some(code));
                assert_eq!(is_duplicate_key(&error), code == 11_000);
                assert_eq!(is_confirmed_body_retry(&error), code == 11_000);
            }
            let concern = concern_error(code, &[]);
            assert_eq!(driver_code(&concern), Some(code));
            assert!(!is_duplicate_key(&concern));
            assert!(!is_confirmed_body_retry(&concern));
        }
        let other = Error::custom("fixture");
        assert_eq!(driver_code(&other), None);
        assert!(!is_duplicate_key(&other));
        assert!(!is_confirmed_body_retry(&other));
    }

    #[test]
    fn unknown_commit_label_wins() {
        // Labels, body retry without a duplicate, body retry with a duplicate, commit failure
        for (labels, plain_retry, duplicate_retry, failure) in [
            (&[][..], false, true, "failed"),
            (&["TransientTransactionError"][..], true, true, "transient"),
            (
                &["UnknownTransactionCommitResult"][..],
                false,
                false,
                "unknown",
            ),
            (
                &[
                    "TransientTransactionError",
                    "UnknownTransactionCommitResult",
                ][..],
                false,
                false,
                "unknown",
            ),
            (
                &[
                    "UnknownTransactionCommitResult",
                    "TransientTransactionError",
                ][..],
                false,
                false,
                "unknown",
            ),
            (
                &[
                    "transientTransactionError",
                    "UnknownTransactionCommitResult ",
                ][..],
                false,
                true,
                "failed",
            ),
            (&["SyntheticLabel"][..], false, true, "failed"),
            (
                &["SyntheticLabel", "TransientTransactionError"][..],
                true,
                true,
                "transient",
            ),
            (
                &[
                    "UnknownTransactionCommitResult",
                    "SyntheticLabel",
                    "TransientTransactionError",
                ][..],
                false,
                false,
                "unknown",
            ),
            (
                &[
                    "TransientTransactionError",
                    "UnknownTransactionCommitResult ",
                ][..],
                true,
                true,
                "transient",
            ),
        ] {
            for (replacement, code, duplicate) in [
                (None, Some(11_000), false),
                (Some(command_error(11_000)), Some(11_000), true),
                (Some(write_error(11_000)), Some(11_000), true),
                (Some(command_error(-11_000)), Some(-11_000), false),
                (Some(write_error(112)), Some(112), false),
                (Some(Error::custom("fixture")), None, false),
            ] {
                let mut error = concern_error(11_000, labels);
                if let Some(replacement) = replacement {
                    *error.kind = *replacement.kind;
                }
                assert_eq!(is_duplicate_key(&error), duplicate);
                assert_eq!(is_transient(&error), plain_retry);
                assert_eq!(
                    is_confirmed_body_retry(&error),
                    if duplicate {
                        duplicate_retry
                    } else {
                        plain_retry
                    }
                );
                let rendered = error.to_string();
                let kind = format!("{:?}", error.kind);
                let (actual, returned) = match CommitFailure::from(error) {
                    CommitFailure::Unknown(value) => ("unknown", value),
                    CommitFailure::Transient(value) => ("transient", value),
                    CommitFailure::Failed(value) => ("failed", value),
                };
                assert_eq!(actual, failure);
                assert_eq!(driver_code(&returned), code);
                assert_eq!(returned.to_string(), rendered);
                assert_eq!(format!("{:?}", returned.kind), kind);
                assert_eq!(
                    returned.contains_label(TRANSIENT_TRANSACTION_ERROR),
                    labels.contains(&"TransientTransactionError")
                );
                assert_eq!(
                    returned.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
                    labels.contains(&"UnknownTransactionCommitResult")
                );
                for &label in labels {
                    assert!(returned.contains_label(label));
                }
            }
        }
    }

    #[test]
    fn driver_code_keeps_top_level_payloads() {
        for code in [i32::MIN, 11_000, i32::MAX] {
            for error in [command_error(code), write_error(code)] {
                assert_eq!(driver_code(&error), Some(code));
                assert_eq!(is_duplicate_key(&error), code == 11_000);
                assert_eq!(is_confirmed_body_retry(&error), code == 11_000);
            }
            let concern = concern_error(code, &[]);
            assert_eq!(driver_code(&concern), Some(code));
            assert!(!is_duplicate_key(&concern));
            assert!(!is_confirmed_body_retry(&concern));
        }

        let batch = deserialize_from_document(doc! {
            "writeErrors": [{"index": 0_i32, "code": 11_000_i32, "errmsg": "duplicate"}],
            "writeConcernError": {
                "code": 112_i32, "codeName": "Synthetic", "errmsg": "write concern",
            },
        })
        .unwrap();
        let batch = Error::from(ErrorKind::InsertMany(batch));
        assert_eq!(driver_code(&batch), None);
        assert!(!is_duplicate_key(&batch));
        assert!(!is_confirmed_body_retry(&batch));

        let timeout = Error::from(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "synthetic driver timeout",
        ));
        assert_eq!(driver_code(&timeout), None);
        assert!(!is_duplicate_key(&timeout));
        assert!(!is_transient(&timeout));
        assert!(!is_confirmed_body_retry(&timeout));
    }

    struct CommitReplies(VecDeque<Result<(), Error>>);

    impl CommitOperation for CommitReplies {
        type Error = Error;

        async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
            self.0
                .pop_front()
                .expect("unexpected extra commit call")
                .map_err(CommitFailure::from)
        }
    }

    #[tokio::test]
    async fn commit_classification_keeps_driver_error_and_uncertainty() {
        const UNKNOWN: &str = UNKNOWN_TRANSACTION_COMMIT_RESULT;
        const TRANSIENT: &str = TRANSIENT_TRANSACTION_ERROR;

        // A transient write concern retains its own signed code and unrelated label.
        let mut operation = CommitReplies(VecDeque::from([
            Err(concern_error(
                -112,
                &["SyntheticDetail", "TransientTransactionError"],
            )),
            Ok(()),
        ]));
        let CommitResolution::Retry(returned) = commit_with(&mut operation).await else {
            panic!("expected a confirmed transient failure");
        };
        let ErrorKind::Write(WriteFailure::WriteConcernError(concern)) = returned.kind.as_ref()
        else {
            panic!("expected the original write concern error");
        };
        assert_eq!(concern.code, -112);
        assert!(returned.contains_label("SyntheticDetail"));
        assert!(returned.contains_label("TransientTransactionError"));
        assert!(!returned.contains_label("UnknownTransactionCommitResult"));
        assert!(matches!(operation.0.front(), Some(Ok(()))));

        for (errors, expected_tag, expected_code) in [
            (vec![concern_error(112, &[TRANSIENT])], "retry", 112),
            (vec![command_error(11_000)], "failed", 11_000),
            (
                vec![
                    concern_error(64, &[UNKNOWN, TRANSIENT]),
                    concern_error(112, &[TRANSIENT]),
                ],
                "unknown",
                112,
            ),
            (
                vec![concern_error(64, &[UNKNOWN]), write_error(11_000)],
                "unknown",
                11_000,
            ),
            (
                (60..65)
                    .map(|code| concern_error(code, &[UNKNOWN]))
                    .collect(),
                "unknown",
                64,
            ),
        ] {
            let expected = errors.last().expect("nonempty reply script").clone();
            let replies = errors.into_iter().map(Err).chain([Ok(())]).collect();
            let mut operation = CommitReplies(replies);
            let (tag, returned) = match commit_with(&mut operation).await {
                CommitResolution::Retry(error) => ("retry", error),
                CommitResolution::Unknown(error) => ("unknown", error),
                CommitResolution::Failed(error) => ("failed", error),
                CommitResolution::Committed => panic!("unexpected success after driver errors"),
            };
            assert_eq!(tag, expected_tag);
            assert_eq!(driver_code(&returned), Some(expected_code));
            assert_eq!(returned.to_string(), expected.to_string());
            let expected_kind = format!("{:?}", expected.kind);
            assert_eq!(format!("{:?}", returned.kind), expected_kind);
            for label in [UNKNOWN, TRANSIENT] {
                let expected_label = expected.contains_label(label);
                assert_eq!(returned.contains_label(label), expected_label);
            }
            assert_eq!(operation.0.len(), 1);
            assert!(matches!(operation.0.front(), Some(Ok(()))));
        }

        // Earlier uncertainty affects the resolution. Only the final reply supplies labels.
        for labels in [
            &[][..],
            &[TRANSIENT][..],
            &[UNKNOWN][..],
            &[UNKNOWN, TRANSIENT][..],
        ] {
            let mut replies = VecDeque::new();
            for _ in 0..4 {
                replies.push_back(Err(concern_error(64, &[UNKNOWN, "EarlierReply"])));
            }
            replies.push_back(Err(concern_error(64, labels)));
            replies.push_back(Ok(()));
            let mut operation = CommitReplies(replies);
            let CommitResolution::Unknown(error) = commit_with(&mut operation).await else {
                panic!("the fifth driver error cannot authorize replay");
            };
            assert_eq!(operation.0.len(), 1);
            assert!(matches!(operation.0.front(), Some(Ok(()))));
            assert_eq!(driver_code(&error), Some(64));
            assert_eq!(error.contains_label(UNKNOWN), labels.contains(&UNKNOWN));
            assert_eq!(error.contains_label(TRANSIENT), labels.contains(&TRANSIENT));
            assert!(!error.contains_label("EarlierReply"));
        }
    }
}
