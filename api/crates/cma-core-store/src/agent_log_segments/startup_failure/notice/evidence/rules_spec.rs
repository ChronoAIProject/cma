verus! {

pub open spec fn startup_notice_numbers_rule(
    claim: &NoticeClaim<'_>, numbers: Result<NoticeNumbers, NumbersRefusal>,
) -> bool {
    let largest = i64::MAX as int;
    match numbers {
        Ok(numbers) => {
            &&& (numbers.prior as int, numbers.origin as int) == (claim.revision as int, claim.origin as int)
            &&& (numbers.revision as int, numbers.position as int) == (claim.revision + 1, claim.position + 1)
        },
        Err(NumbersRefusal::TooLarge(number)) => {
            &&& (claim.revision > largest ==> number == NoticeNumber::Prior(claim.revision))
            &&& (claim.revision <= largest ==> claim.revision < largest && (if claim.position > largest {
                number == NoticeNumber::Position(claim.position)
            } else {
                claim.position < largest && claim.origin > largest && number == NoticeNumber::Origin(claim.origin)
            }))
        },
        Err(NumbersRefusal::LastRevision) => claim.revision == largest,
        Err(NumbersRefusal::LastPosition) => claim.revision < largest && claim.position == largest,
    }
}

pub open spec fn notice_named(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(stored) && stored@ == expected@
}

#[verifier::prophetic]
pub open spec fn startup_notice_covers_rule<E, F: FnOnce() -> Result<String, E>>(
    row: (Option<i64>, Option<i64>), notice: &StoredNotice<'_>, operation: &str, numbers: &NoticeNumbers, digest: F,
    covers: Result<bool, E>,
) -> bool {
    let covered = {
        &&& row == (Some(numbers.revision), Some(numbers.position))
        &&& notice_named(notice.operation, operation)
        &&& (notice.prior, notice.origin) == (Some(numbers.prior), Some(numbers.origin))
        &&& (notice.revision, notice.position) == (Some(numbers.revision), Some(numbers.position))
    };
    match covers {
        Ok(true) => covered && exists|payload: String| #[trigger] digest.ensures((), Ok(payload))
            && (notice.payload matches Some(stored) && stored@ == payload@),
        Ok(false) => !covered || exists|payload: String| #[trigger] digest.ensures((), Ok(payload))
            && !(notice.payload matches Some(stored) && stored@ == payload@),
        Err(error) => covered && digest.ensures((), Err(error)),
    }
}

#[verifier::prophetic]
pub open spec fn startup_pin_rule<S, E, F: FnOnce() -> Result<bool, E>>(
    claimed: Option<&S>, pin: F, pinned: Result<bool, E>,
) -> bool {
    if claimed is Some { pinned matches Ok(pinned) && !pinned } else { pin.ensures((), pinned) }
}

#[verifier::prophetic]
pub open spec fn startup_record_rule<D, E, F: Fn(&D, &D) -> bool, B: FnOnce() -> Result<Option<D>, E>>(
    stored: &D, claimed: &D, same: F, before_notice: B, matches: Result<bool, E>,
) -> bool {
    match matches {
        Ok(true) => same.ensures((stored, claimed), true) || exists|earlier: D|
            #[trigger] before_notice.ensures((), Ok(Some(earlier))) && same.ensures((&earlier, claimed), true),
        Ok(false) => same.ensures((stored, claimed), false) && (before_notice.ensures((), Ok(None))
            || exists|earlier: D| #[trigger] before_notice.ensures((), Ok(Some(earlier)))
                && same.ensures((&earlier, claimed), false)),
        Err(error) => same.ensures((stored, claimed), false) && before_notice.ensures((), Err(error)),
    }
}

pub open spec fn startup_notice_use_rule(
    notice: &StoredNotice<'_>, claim: &NoticeClaim<'_>, payload: Option<&str>, used: NoticeUse,
) -> bool {
    let largest = i64::MAX as int;
    let stored = |stored: Option<i64>, number: int| stored matches Some(value) && value as int == number;
    let own = notice_named(notice.operation, claim.operation);
    let prior = own && stored(notice.prior, claim.revision as int);
    let request = prior && claim.position < u64::MAX && (payload matches Some(payload) && notice_named(notice.payload, payload));
    let origin = request && stored(notice.origin, claim.origin as int);
    let revision = origin && stored(notice.revision, claim.revision + 1);
    match used {
        NoticeUse::Unused => !own || (claim.revision <= largest && !prior),
        NoticeUse::LastPosition => prior && claim.position == u64::MAX,
        NoticeUse::NoPayload => prior && claim.position < u64::MAX && payload is None,
        NoticeUse::TooLarge(NoticeNumber::Prior(number)) => own && number == claim.revision && number > largest,
        NoticeUse::TooLarge(NoticeNumber::Origin(number)) => request && number == claim.origin && number > largest,
        NoticeUse::TooLarge(NoticeNumber::Revision(number)) => origin && number == claim.revision + 1 && number > largest,
        NoticeUse::TooLarge(NoticeNumber::Position(number)) => revision && number == claim.position + 1 && number > largest,
        NoticeUse::Conflict => {
            &&& prior && claim.position < u64::MAX && payload is Some && !(revision && stored(notice.position, claim.position + 1))
            &&& (request ==> claim.origin <= largest) && (origin ==> claim.revision < largest)
            &&& (revision ==> claim.position < largest)
        },
        NoticeUse::Continue { revision: next, position } => revision && stored(notice.position, claim.position + 1)
            && (next as int, position as int) == (claim.revision + 1, claim.position + 1),
    }
}

pub open spec fn startup_notice_position_rule(
    stored: Option<&str>, expected: &str, head: Option<i64>, last: u64, position: Option<u64>,
) -> bool {
    match position {
        Some(position) => notice_named(stored, expected) && 0 < position <= last
            && (head matches Some(head) && head as int == position as int),
        None => !(notice_named(stored, expected) && (head matches Some(head) && 0 < head as int <= last as int)),
    }
}

#[verifier::prophetic]
pub open spec fn startup_notice_recorded_rule<E, F: FnOnce() -> Result<String, E>>(
    agent: (&str, &str), position: (u64, u64), sign_in: bool, expected: &str, digest: F, recorded: Result<bool, E>,
) -> bool {
    let own = agent.0@ == agent.1@ && position.0 == position.1 && sign_in;
    match recorded {
        Ok(recorded) => (!own && !recorded) || (own && exists|kind: String| #[trigger] digest.ensures((), Ok(kind))
            && recorded == (kind@ == expected@)),
        Err(error) => own && digest.ensures((), Err(error)),
    }
}

}
