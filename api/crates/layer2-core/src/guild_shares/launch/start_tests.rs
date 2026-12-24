use super::*;
use crate::{
    guild_shares::{GuildShare, GuildShareId, GuildShareState},
    AgentId, SubjectId,
};
use std::num::NonZeroU32;

const GRANTED: &str = "2026-12-23T10:00:00Z";
const EXPIRES: &str = "2026-12-30T10:00:00Z";

fn share() -> GuildShare {
    GuildShare {
        share_id: GuildShareId::generate(),
        owner: SubjectId::new("owner-a"),
        guild_workspace_id: "gws_alpha".into(),
        current_agent_id: AgentId("agt_a".into()),
        agent_lineage: vec![AgentId("agt_a".into())],
        state: GuildShareState::Active,
        mapping_version: 1,
        created_at: GRANTED.into(),
        updated_at: GRANTED.into(),
    }
}

/// An active grant of `share` that has taken `used_today` starts on its
/// first day and `used_total` in all.
fn grant(share: &GuildShare, used_today: u64, used_total: u64) -> GuildLaunchGrant {
    GuildLaunchGrant {
        grant_id: GuildLaunchGrantId::generate(),
        owner: share.owner.clone(),
        guild_workspace_id: share.guild_workspace_id.clone(),
        share_id: share.share_id.clone(),
        agent_id: share.current_agent_id.clone(),
        mapping_version: share.mapping_version,
        access: GuildLaunchAccess::Owner,
        state: GuildLaunchGrantState::Active,
        end: None,
        granted_at: GRANTED.into(),
        expires_at: EXPIRES.into(),
        used_total,
        usage_day: GRANTED[..10].into(),
        used_today,
        admission_fence: 0,
        key_sha256: crate::document_artifacts::digest(b"key"),
        owner_last_disabled_ms: None,
    }
}

fn limits(daily: u32, total: u32) -> GuildLaunchLimits {
    GuildLaunchLimits {
        daily: NonZeroU32::new(daily).unwrap(),
        total: NonZeroU32::new(total).unwrap(),
    }
}

#[test]
fn nothing_can_start_while_launches_are_off_or_a_limit_is_unconfigured() {
    let (five, twenty) = (NonZeroU32::new(5), NonZeroU32::new(20));
    let policy = |enabled, daily_limit, total_limit| GuildLaunchPolicy {
        enabled,
        daily_limit,
        total_limit,
    };
    assert_eq!(policy(true, five, twenty).limits(), Some(limits(5, 20)));
    assert_eq!(policy(false, five, twenty).limits(), None);
    assert_eq!(policy(true, None, twenty).limits(), None);
    assert_eq!(policy(true, five, None).limits(), None);
    assert_eq!(GuildLaunchPolicy::default().limits(), None);
}

#[test]
fn a_start_is_counted_in_its_utc_day_and_a_new_day_begins_at_one() {
    let share = share();
    let before = grant(&share, 2, 5);
    let same_day = before
        .started(&share, "2026-12-23T23:59:59Z", &limits(5, 20))
        .unwrap();
    assert_eq!(
        (
            same_day.used_today,
            same_day.used_total,
            same_day.usage_day.as_str()
        ),
        (3, 6, "2026-12-23")
    );
    // Midnight UTC, whatever the local day of anyone involved.
    let next_day = same_day
        .started(&share, "2026-12-24T00:00:00Z", &limits(5, 20))
        .unwrap();
    assert_eq!(
        (
            next_day.used_today,
            next_day.used_total,
            next_day.usage_day.as_str()
        ),
        (1, 7, "2026-12-24")
    );
    // Counting changes nothing else about the grant.
    let mut uncounted = next_day.clone();
    (uncounted.used_today, uncounted.used_total) = (before.used_today, before.used_total);
    uncounted.usage_day = before.usage_day.clone();
    assert_eq!(uncounted, before);
}

#[test]
fn a_grant_at_a_limit_takes_no_start() {
    let share = share();
    let today = "2026-12-23T12:00:00Z";
    assert_eq!(
        grant(&share, 5, 5).started(&share, today, &limits(5, 20)),
        Err(GuildLaunchStartRefusal::DailyLimitReached {
            retry_at: "2026-12-24T00:00:00Z".into()
        })
    );
    // The daily count lifts with the day. The total never does.
    assert!(grant(&share, 5, 5)
        .started(&share, "2026-12-24T00:00:00Z", &limits(5, 20))
        .is_ok());
    for now in [today, "2026-12-24T00:00:00Z"] {
        assert_eq!(
            grant(&share, 0, 20).started(&share, now, &limits(5, 20)),
            Err(GuildLaunchStartRefusal::TotalLimitReached)
        );
    }
    // The limits are the ones in force at the start, not at the grant.
    assert_eq!(
        grant(&share, 2, 5).started(&share, today, &limits(2, 20)),
        Err(GuildLaunchStartRefusal::DailyLimitReached {
            retry_at: "2026-12-24T00:00:00Z".into()
        })
    );
    assert_eq!(
        grant(&share, 2, 5).started(&share, today, &limits(5, 5)),
        Err(GuildLaunchStartRefusal::TotalLimitReached)
    );
}

#[test]
fn a_grant_takes_no_start_once_it_expired_or_its_share_moved_on() {
    let share = share();
    let (today, unlimited) = ("2026-12-23T12:00:00Z", limits(5, 20));
    let active = grant(&share, 0, 0);
    assert!(active.started(&share, today, &unlimited).is_ok());
    assert!(active.open_at(&share, today));

    // The last instant of the grant is already too late.
    for now in [EXPIRES, "2026-12-31T00:00:00Z"] {
        assert_eq!(
            active.started(&share, now, &unlimited),
            Err(GuildLaunchStartRefusal::Expired)
        );
        assert!(!active.open_at(&share, now));
    }
    assert!(active
        .started(&share, "2026-12-30T09:59:59Z", &unlimited)
        .is_ok());

    // The grant still reads active, but the share it was given for has
    // moved to a later version: by restore, by a replaced Agent, by closing.
    let mut later = share.clone();
    later.mapping_version = 2;
    let mut replaced = later.clone();
    replaced.current_agent_id = AgentId("agt_b".into());
    replaced.agent_lineage.push(AgentId("agt_b".into()));
    let mut cancelled = later.clone();
    cancelled.state = GuildShareState::Cancelled;
    let mut same_version_cancelled = share.clone();
    same_version_cancelled.state = GuildShareState::Cancelled;
    for moved in [&later, &replaced, &cancelled, &same_version_cancelled] {
        assert_eq!(
            active.started(moved, today, &unlimited),
            Err(GuildLaunchStartRefusal::NotCovered)
        );
        assert!(!active.open_at(moved, today));
    }

    let ended = active.ended(GuildLaunchEndReason::Revoked, today.into());
    assert_eq!(
        ended.started(&share, today, &unlimited),
        Err(GuildLaunchStartRefusal::NotCovered)
    );
    // A clock that cannot be read starts nothing.
    assert_eq!(
        active.started(&share, "soon", &unlimited),
        Err(GuildLaunchStartRefusal::NotCovered)
    );
    assert!(!active.open_at(&share, "soon"));
}

#[test]
fn run_keys_are_bounded_printable_ascii() {
    for key in ["run-1", "a", &"k".repeat(MAX_USE_KEY_BYTES), "01J:run/7"] {
        assert!(valid_use_key(key), "{key}");
    }
    for key in [
        "",
        "two words",
        "tab\there",
        "naïve",
        &"k".repeat(MAX_USE_KEY_BYTES + 1),
    ] {
        assert!(!valid_use_key(key), "{key}");
    }
}

#[test]
fn a_refusal_before_any_command_is_a_settled_record_without_one() {
    let share = share();
    let grant = grant(&share, 0, 0);
    let at = "2026-12-23T12:00:00Z";
    let refused = GuildLaunchUse::refused(
        &share,
        Some(&grant),
        "run-1",
        "guild_launch_grant_expired",
        at,
    );
    refused.validate().unwrap();
    assert_eq!(refused.state, GuildLaunchUseState::Refused);
    assert!(!refused.state.open());
    assert_eq!(
        refused.refusal.as_deref(),
        Some("guild_launch_grant_expired")
    );
    assert_eq!(refused.grant_id.as_ref(), Some(&grant.grant_id));
    assert_eq!(
        (refused.command_id.as_ref(), refused.turn_sequence),
        (None, None)
    );
    assert_eq!(refused.settled_at.as_deref(), Some(at));

    let ungranted = GuildLaunchUse::refused(&share, None, "run-2", "guild_launch_not_granted", at);
    ungranted.validate().unwrap();
    assert_eq!(ungranted.grant_id, None);

    // A record claiming more than a refusal can is not accepted.
    let mut started = refused.clone();
    started.turn_sequence = Some(3);
    assert!(started.validate().is_err());
    let mut unexplained = refused.clone();
    unexplained.refusal = None;
    assert!(unexplained.validate().is_err());
    let mut open = refused;
    open.settled_at = None;
    assert!(open.validate().is_err());
}
