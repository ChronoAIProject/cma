verus! {

pub open spec fn stored_whole_number_rule(wide: Option<i64>, narrow: Option<i32>, number: Option<i64>) -> bool {
    match number {
        Some(value) => wide == Some(value) || wide is None && narrow is Some && narrow->0 as int == value as int,
        None => wide is None && narrow is None,
    }
}

pub open spec fn utc_day_rule(clock_ms: i64, day: i64) -> bool {
    day as int * 86_400_000 <= clock_ms as int && (clock_ms as int) < (day as int + 1) * 86_400_000
}

pub open spec fn coverage_may_start_rule(first_day: i64, today: i64, allowed: bool) -> bool {
    allowed == (first_day as int == today as int + 1)
}

pub open spec fn coverage_start_raced_rule(contained: bool, code: Option<i32>, raced: bool) -> bool {
    raced == (contained && code == Some(11000i32))
}

/// The closed day lies at least two days before today.
pub open spec fn days_elapsed(day: i64, today: i64) -> bool {
    day as int + 2 <= today as int
}

pub open spec fn elapsed_rule(day: i64, today: i64, done: bool) -> bool {
    done == days_elapsed(day, today)
}

/// The fields that a contained start checks before it looks at the closed day.
pub open spec fn certificate_exact(row: Certificate, first_day: i64) -> bool {
    row.first_day == Some(first_day) && row.admissions is Some && row.admissions->0 >= 0 && row.current_version && row.closed_day is Some
}

pub open spec fn coverage_health_rule(
    hold: bool, contained: bool, found: Option<Option<Certificate>>, first_day: i64, today: Option<i64>, step: HealthStep,
) -> bool {
    if hold {
        step == HealthStep::Known(CoverageHealth::Held)
    } else {
        match found {
            None => step is ReadCertificate,
            Some(None) => step == HealthStep::Known(CoverageHealth::Missing),
            Some(Some(row)) => {
                let exact = certificate_exact(row, first_day);
                let fresh = row.closed_day->0 as int == first_day as int - 1;
                let closed = row.closed_day->0 >= first_day;
                match step {
                    HealthStep::ReadCertificate => false,
                    HealthStep::AskClock => contained && exact && closed && today is None,
                    HealthStep::Known(CoverageHealth::Healthy) => !contained || exact && (fresh || closed && today is Some && days_elapsed(row.closed_day->0, today->0)),
                    HealthStep::Known(CoverageHealth::Invalid) => contained && !(exact && (fresh || closed && (today is None || days_elapsed(row.closed_day->0, today->0)))),
                    HealthStep::Known(_) => false,
                }
            },
        }
    }
}

pub open spec fn confirmed_coverage_rule(health: CoverageHealth, confirmed: ConfirmedCoverage) -> bool {
    match confirmed {
        ConfirmedCoverage::Absent => health is Missing,
        ConfirmedCoverage::Usable => health is Healthy,
        ConfirmedCoverage::Held => health is Held,
        ConfirmedCoverage::HoldFirst => health is Invalid,
    }
}

pub open spec fn coverage_writable_rule(held: bool, writable: bool) -> bool {
    writable != held
}

/// The number that one term stands for in the row and at the clock of the server.
pub open spec fn day_value(term: DayTerm, first_day: int, closed_day: int, today: int) -> int {
    match term {
        DayTerm::Day(day) => day as int,
        DayTerm::FirstDay => first_day,
        DayTerm::ClosedDay => closed_day,
        DayTerm::Today => today,
    }
}

pub open spec fn day_check_holds(check: DayCheck, first_day: int, closed_day: int, today: int) -> bool {
    let left = day_value(check.left, first_day, closed_day, today);
    let right = day_value(check.right, first_day, closed_day, today);
    match check.compare {
        Compare::AtLeast => left >= right,
        Compare::Above => left > right,
        Compare::AtMost => left <= right,
    }
}

pub open spec fn day_window_holds(window: [DayCheck; 4], first_day: int, closed_day: int, today: int) -> bool {
    &&& day_check_holds(window@[0], first_day, closed_day, today)
    &&& day_check_holds(window@[1], first_day, closed_day, today)
    &&& day_check_holds(window@[2], first_day, closed_day, today)
    &&& day_check_holds(window@[3], first_day, closed_day, today)
}

pub open spec fn admission_window_rule(day: i64, window: [DayCheck; 4]) -> bool {
    forall|first_day: int, closed_day: int, today: int| today <= i64::MAX ==> (#[trigger] day_window_holds(window, first_day, closed_day, today)
        <==> first_day <= day && closed_day < day && day <= today && today <= day + 1)
}

pub open spec fn compare_operator_rule(compare: Compare, operator: &str) -> bool {
    match compare {
        Compare::AtLeast => operator@ == "$gte"@,
        Compare::Above => operator@ == "$gt"@,
        Compare::AtMost => operator@ == "$lte"@,
    }
}

pub open spec fn coverage_lookup_rule(held: bool, asked: &str, configured: &str, lookup: CoverageLookup) -> bool {
    match lookup {
        CoverageLookup::Retired => asked@ != configured@,
        CoverageLookup::Refuse => asked@ == configured@ && held,
        CoverageLookup::Configured => asked@ == configured@ && !held,
    }
}

/// What containment requires before the certificate may close anything.
pub open spec fn certificate_ordered(row: Certificate) -> bool {
    &&& row.first_day is Some && row.closed_day is Some && row.admissions is Some
    &&& 0 <= row.first_day->0 <= row.closed_day->0 && row.admissions->0 >= 0
}

pub open spec fn closed_day_rule(
    hold: bool, contained: bool, day: i64, found: Option<Option<Certificate>>, today: Option<i64>, answer: ClosedDay,
) -> bool {
    if hold {
        answer is Open
    } else {
        match found {
            None => answer is ReadCertificate,
            Some(None) => answer is Open,
            Some(Some(row)) => {
                let usable = !contained || certificate_ordered(row) && today is Some && days_elapsed(row.closed_day->0, today->0);
                match answer {
                    ClosedDay::ReadCertificate => false,
                    ClosedDay::Closed => usable && row.first_day is Some && row.closed_day is Some && row.first_day->0 <= day <= row.closed_day->0,
                    ClosedDay::Unreadable => !contained && (row.first_day is None || row.first_day->0 <= day && row.closed_day is None),
                    ClosedDay::AskClock => contained && certificate_ordered(row) && today is None,
                    ClosedDay::Open => {
                        ||| contained && !certificate_ordered(row)
                        ||| contained && today is Some && !days_elapsed(row.closed_day->0, today->0)
                        ||| usable && row.first_day is Some && (day < row.first_day->0 || row.closed_day is Some && day > row.closed_day->0)
                    },
                }
            },
        }
    }
}

}
