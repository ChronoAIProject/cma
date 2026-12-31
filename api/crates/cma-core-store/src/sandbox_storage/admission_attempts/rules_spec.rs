verus! {
pub open spec fn admission_attempt_end_rule<T, E>(attempted: AttemptedAdmission<T, E>, end: AttemptEnd<T, E>) -> bool {
    match attempted {
        AttemptedAdmission::NotStarted(error) => end == AttemptEnd::<T, E>::Refused { abort: false, error },
        AttemptedAdmission::Refused(error) => end == AttemptEnd::<T, E>::Refused { abort: true, error },
        AttemptedAdmission::Written(answer) => end == AttemptEnd::<T, E>::Commit(answer),
    }
}

pub open spec fn settled_commit_rule<S, R, E>(read: Option<StoredAdmission<S>>, receipt: R, error: E, settled: SettledCommit<S, R, E>) -> bool {
    match settled {
        SettledCommit::Created { stored, receipt: kept } => read == Some(StoredAdmission::Own(stored)) && kept == receipt,
        SettledCommit::Existing(stored) => read == Some(StoredAdmission::Other(stored)),
        SettledCommit::Unknown(kept) => read is None && kept == error,
    }
}

pub open spec fn read_back_source_rule<S, W>(stored: Option<S>, written: Option<W>, source: ReadBackSource<S, W>) -> bool {
    match source {
        ReadBackSource::Stored(row) => stored == Some(row),
        ReadBackSource::Written(rows) => stored is None && written == Some(rows),
        ReadBackSource::Nothing => stored is None && written is None,
    }
}

pub open spec fn serving_lane_rule<L>(machine_included: bool, machine: L, agent: L, lane: L) -> bool {
    lane == if machine_included { machine } else { agent }
}

pub open spec fn refused_admission_step_rule<R, E, H>(refused: RefusedAdmission<R, E, H>, step: AdmissionStep<R, E, H>) -> bool {
    match refused {
        RefusedAdmission::Refused(refusal) => step == AdmissionStep::<R, E, H>::Finish(refusal),
        RefusedAdmission::Duplicate => step == AdmissionStep::<R, E, H>::Replay,
        RefusedAdmission::LeaseBusy(due) => step == AdmissionStep::<R, E, H>::Wait(due),
        RefusedAdmission::Repeat(error) => step == AdmissionStep::<R, E, H>::Again(error),
        RefusedAdmission::Driver { transient, error } => {
            &&& transient ==> step == AdmissionStep::<R, E, H>::Again(error)
            &&& !transient ==> step == AdmissionStep::<R, E, H>::Unavailable(error)
        },
    }
}

pub open spec fn first_health_request_rule<H>(due: Option<H>, requested: bool, request: Option<H>) -> bool {
    if requested { request is None } else { request == due }
}

pub open spec fn admission_attempt_terms_rule(elapsed: u64, failures: usize, attempt: AdmissionAttempt) -> bool {
    &&& attempt.wait_for_prepared_lease == (elapsed < 2_500_000_000)
    &&& attempt.retrying == (failures > 0)
}

pub open spec fn prepared_lease_pause_rule(elapsed: u64, pause: u64) -> bool {
    &&& pause <= 50_000_000
    &&& elapsed >= 2_500_000_000 ==> pause == 0
    &&& elapsed < 2_500_000_000 ==> pause > 0 && elapsed + pause <= 2_500_000_000
    &&& elapsed < 2_500_000_000 && pause < 50_000_000 ==> elapsed + pause == 2_500_000_000
}

pub open spec fn admission_commit_step_rule<E>(resolution: CommitResolution<E>, step: AdmissionCommit<E>) -> bool {
    match step {
        AdmissionCommit::Created => resolution is Committed,
        AdmissionCommit::Again(error) => resolution == CommitResolution::Retry(error),
        AdmissionCommit::ReadBack(error) => resolution == CommitResolution::Unknown(error),
        AdmissionCommit::Unavailable(error) => resolution == CommitResolution::Failed(error),
    }
}
}
