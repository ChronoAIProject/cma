use cma_core_store::{
    agent_commands::ApplyError as CommandApplyError,
    agent_log_segments::{
        startup_failure::projection::classification::{
            command_refusal, invalid, rules::*, startup_failure, ApplyError,
        },
        TransactionLogError,
    },
    guarded::GuardedWriteError,
    sandbox_storage::event_append::EventAppendError,
    startup_open::{StartupSkillFailure, SKILL_FAILURE},
};
use cma_operation_runner::fenced_timeout::RollbackCause;
use layer2_core::{
    budget::BudgetError,
    sandbox::{agent_io::CommandLedgerError, store::SandboxStoreError},
};
use mongodb::{
    bson::{doc, serialize_to_bson, Document},
    error::Error,
};

#[test]
fn a_cause_and_a_skill_refusal_name_one_failure() {
    use RollbackCause::{CreateCredentialExpiry, Deadline, EffectRefused};
    let failure = |cause, reservation: &Document| {
        startup_failure(cause, reservation)
            .map(|failure| (failure.class, failure.detail))
            .map_err(|error| match error {
                ApplyError::Domain(SandboxStoreError::Corrupt(text)) => text,
                other => panic!("{other:?}"),
            })
    };
    let named = |class: &str, detail: &str| Ok((class.to_owned(), detail.to_owned()));
    let none = doc! {};
    assert_eq!(
        failure(Deadline, &none),
        named(
            "agent_startup_deadline",
            "The admitted Agent startup deadline elapsed"
        )
    );
    assert_eq!(
        failure(EffectRefused, &none),
        named(
            "agent_startup_refused",
            "The receiver refused the admitted Agent startup"
        )
    );
    let expired = Err("Sandbox credential expiry cannot roll back Agent startup".to_owned());
    assert_eq!(failure(CreateCredentialExpiry, &none), expired);
    for skill in [
        StartupSkillFailure::Invalid,
        StartupSkillFailure::Missing,
        StartupSkillFailure::NotFound,
    ] {
        let stored = doc! { SKILL_FAILURE: serialize_to_bson(&skill).unwrap() };
        let public = skill.public_failure();
        assert_eq!(
            failure(EffectRefused, &stored),
            Ok((public.class, public.detail))
        );
        assert_eq!(
            failure(Deadline, &stored),
            Err("Deadline rollback has an Agent skill refusal".to_owned())
        );
        assert_eq!(failure(CreateCredentialExpiry, &stored), expired);
    }
    // An undecodable refusal is reported before the cause is read.
    let damaged = failure(CreateCredentialExpiry, &doc! { SKILL_FAILURE: "other" });
    assert!(damaged.is_err() && damaged != expired);
}

#[test]
fn only_an_overtaken_settlement_is_a_conflict() {
    use CommandLedgerError::*;
    let refusals = [
        Budget(BudgetError::OwnerExhausted),
        OwnerBudgetExhausted { reset_at: 1 },
        AdmissionPaused,
        SessionCapacityUnavailable,
        ApprovalRequiresExternalCaller,
        Invalid,
        NotFound,
        IdempotencyConflict,
        Conflict,
        ControlBusy,
        KnownAborted,
        StaleClaim,
        NotAdmissible,
        QueueFull,
        Corrupt,
        Unavailable,
    ];
    for refusal in refusals {
        let overtaken = matches!(refusal, Conflict | StaleClaim);
        let seen = command_refusal(&refusal);
        assert_eq!(settlement_overtaken(seen), overtaken, "{refusal:?}");
        assert_eq!(seen == CommandRefusal::StaleClaim, refusal == StaleClaim);
        assert_eq!(seen == CommandRefusal::Conflict, refusal == Conflict);
        let text = format!("Original startup settlement refused: {}", refusal.code());
        let expected = if overtaken {
            SandboxStoreError::Conflict
        } else {
            SandboxStoreError::Corrupt(text)
        };
        assert_eq!(ApplyError::Command(refusal).into_store(), expected);
    }
}

#[test]
fn every_refusal_keeps_its_kind_and_error() {
    let driver = || Error::custom("driver");
    let is_driver = |error: ApplyError| matches!(error, ApplyError::Driver(error) if error.get_custom::<&str>() == Some(&"driver"));
    assert!(is_driver(ApplyError::log(TransactionLogError::Driver(
        driver()
    ))));
    assert!(is_driver(ApplyError::command(CommandApplyError::Driver(
        driver()
    ))));
    assert!(is_driver(ApplyError::event(EventAppendError::Driver(
        driver()
    ))));
    assert!(is_driver(GuardedWriteError::Mongo(driver()).into()));
    assert!(is_driver(driver().into()));
    let domain = |error| match error {
        ApplyError::Domain(error) => error,
        other => panic!("{other:?}"),
    };
    let conflict = SandboxStoreError::SequenceConflict;
    let log = ApplyError::log(TransactionLogError::Domain(conflict.clone()));
    assert_eq!(domain(log), conflict);
    let event = ApplyError::event(EventAppendError::Domain(conflict.clone()));
    assert_eq!(domain(event), conflict);
    assert_eq!(domain(conflict.clone().into()), conflict);
    let corrupt = SandboxStoreError::Corrupt("damaged".into());
    let guarded = GuardedWriteError::Invalid("damaged".into());
    assert_eq!(domain(guarded.into()), corrupt);
    assert_eq!(domain(invalid("damaged")), corrupt);
    let command = CommandApplyError::Domain(CommandLedgerError::QueueFull);
    assert!(matches!(
        ApplyError::command(command),
        ApplyError::Command(CommandLedgerError::QueueFull)
    ));
    assert_eq!(ApplyError::Domain(conflict.clone()).into_store(), conflict);
    let guarded = ApplyError::Driver(driver()).into_guarded();
    assert!(is_driver(guarded.into()));
    let guarded = ApplyError::Domain(conflict.clone()).into_guarded();
    let text = conflict.to_string();
    assert!(matches!(guarded, GuardedWriteError::Invalid(seen) if seen == text));
    let text = driver().to_string();
    assert_eq!(
        ApplyError::Driver(driver()).into_store(),
        SandboxStoreError::Unavailable(text)
    );
}
