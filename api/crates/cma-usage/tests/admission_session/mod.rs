use cma_sandbox_domain::status::AgentStatus;
use cma_usage::{
    admission::{AdmissionCause, AdmissionCeilings, ExistingReserve},
    admission_session_rules::{
        session_admission, session_count_plan, session_count_step, SessionAdmission, SessionCount,
    },
};

#[test]
fn fresh_idle_sessions_read_the_public_cohort_only_when_needed() {
    let ceilings = Ok(AdmissionCeilings {
        active_sessions: Some(2),
        owner_active_sessions: Some(1),
        existing_reserve: ExistingReserve {
            active_sessions: Some(1),
            ..Default::default()
        },
        ..Default::default()
    });
    for existing in [false, true] {
        assert!(matches!(
            session_admission(false, AgentStatus::Ready, &ceilings, AdmissionCause::Fresh, existing),
            SessionAdmission::Check { read_public_cohort, .. } if read_public_cohort == !existing
        ));
    }
    assert!(matches!(
        session_admission(
            false,
            AgentStatus::Ready,
            &Err(()),
            AdmissionCause::Fresh,
            false
        ),
        SessionAdmission::Refuse
    ));
    for (active, status, cause) in [
        (true, AgentStatus::Ready, AdmissionCause::Fresh),
        (false, AgentStatus::Working, AdmissionCause::Fresh),
        (false, AgentStatus::WaitingApproval, AdmissionCause::Fresh),
        (false, AgentStatus::Ready, AdmissionCause::Continuation),
    ] {
        assert!(matches!(
            session_admission(active, status, &Err(()), cause, false),
            SessionAdmission::Allow
        ));
    }
    assert!(matches!(
        session_admission(
            false,
            AgentStatus::Ready,
            &Ok(AdmissionCeilings::default()),
            AdmissionCause::Fresh,
            false
        ),
        SessionAdmission::Allow
    ));
    let owner_only = Ok(AdmissionCeilings {
        owner_active_sessions: Some(1),
        existing_reserve: ExistingReserve {
            active_sessions: Some(1),
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(matches!(
        session_admission(
            false,
            AgentStatus::Ready,
            &owner_only,
            AdmissionCause::Fresh,
            false
        ),
        SessionAdmission::Check {
            read_public_cohort: false,
            ..
        }
    ));
}

#[test]
fn only_positive_limits_issue_counts() {
    assert_eq!(session_count_step(None, None), SessionCount::Skip);
    assert_eq!(session_count_step(Some(0), None), SessionCount::Refuse);
    assert_eq!(
        session_count_step(Some(1), None),
        SessionCount::Query {
            owner: None,
            index: "agents_live_connections",
            limit: 1
        }
    );
    assert_eq!(
        session_count_step(Some(2), Some("owner")),
        SessionCount::Query {
            owner: Some("owner"),
            index: "agents_owner_status_updated",
            limit: 2
        }
    );
}

#[test]
fn global_reserve_refusal_precedes_the_unchanged_owner_count() {
    let ceilings = AdmissionCeilings {
        active_sessions: Some(2),
        owner_active_sessions: Some(3),
        existing_reserve: ExistingReserve {
            active_sessions: Some(2),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        session_count_plan(&ceilings, "owner", true),
        [
            SessionCount::Refuse,
            SessionCount::Query {
                owner: Some("owner"),
                index: "agents_owner_status_updated",
                limit: 3
            }
        ]
    );
    assert!(matches!(
        session_count_plan(&ceilings, "owner", false)[0],
        SessionCount::Query {
            owner: None,
            limit: 2,
            ..
        }
    ));
    assert_eq!(
        session_count_plan(
            &AdmissionCeilings {
                owner_active_sessions: Some(0),
                ..Default::default()
            },
            "owner",
            true
        ),
        [SessionCount::Skip, SessionCount::Refuse]
    );
}
