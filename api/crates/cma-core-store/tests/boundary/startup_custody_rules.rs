use cma_core_store::operation_rules::startup_custody_rules::*;

type Facts<'a> = HoldFacts<'a, &'static str, &'static str, i64>;
type Step<'a> = HoldStep<'a, &'static str, &'static str, i64>;

const CLAIM: &str = "claim";
const PARENTS: &str = "parents";
const LEASE: i64 = 5_100;
const UNSEEN: Facts<'static> = HoldFacts {
    fence: None,
    claim: None,
    parents: None,
    receiver: None,
    incumbent: Some(true),
    parents_pinned: None,
    lease: None,
    claim_pinned: None,
    written: None,
};

/// Carry out every step with a good answer, and refuse at the named one.
fn walk(incumbent: Option<bool>, refused_at: Option<usize>) -> Vec<Step<'static>> {
    let mut seen = HoldFacts {
        incumbent,
        ..UNSEEN
    };
    let mut steps = Vec::new();
    loop {
        let good = refused_at != Some(steps.len());
        let step = hold_step(&seen);
        steps.push(step);
        match step {
            HoldStep::CheckFence => seen.fence = Some(good),
            HoldStep::ReadClaim => seen.claim = Some(good.then_some(&CLAIM)),
            HoldStep::ReadParents(_) => seen.parents = Some(good.then_some(&PARENTS)),
            HoldStep::FenceReceiver(_) => seen.receiver = Some(good),
            HoldStep::PinParents(_) => seen.parents_pinned = Some(good),
            HoldStep::JudgeLease(_) => seen.lease = Some(good.then_some(&LEASE)),
            HoldStep::PinClaim(_) => seen.claim_pinned = Some(good),
            HoldStep::WriteLease(_) => seen.written = Some(good),
            HoldStep::Held(_) | HoldStep::Renewed(_) | HoldStep::Refused => return steps,
        }
    }
}

#[test]
fn a_renewal_pins_its_parents_and_its_claim_before_it_writes() {
    use HoldStep::*;
    let read = [
        CheckFence,
        ReadClaim,
        ReadParents(&CLAIM),
        FenceReceiver(&CLAIM),
    ];
    let renewal = [
        PinParents(&PARENTS),
        JudgeLease(&CLAIM),
        PinClaim(&CLAIM),
        WriteLease(&LEASE),
    ];
    let held = [&read[..], &[JudgeLease(&CLAIM)]].concat();
    let renewed = [&read[..], &renewal[..]].concat();
    for (incumbent, steps, answer) in [
        (None, held, Held(&LEASE)),
        (Some(true), renewed, Renewed(&LEASE)),
        (Some(false), read.to_vec(), Refused),
    ] {
        assert_eq!(walk(incumbent, None), [&steps[..], &[answer]].concat());
        for refused in 0..steps.len() {
            let ended = walk(incumbent, Some(refused));
            assert_eq!(ended, [&steps[..=refused], &[Refused]].concat());
        }
    }
}

#[test]
fn one_missing_parent_ends_the_startup() {
    assert_eq!(
        parents_found(Some(1), Some("workspace"), Some('t')),
        Some((1, "workspace", 't'))
    );
    for missing in 0..3 {
        let here = |place| (place != missing).then_some(place);
        assert_eq!(parents_found(here(0), here(1), here(2)), None);
    }
}

#[test]
fn a_receiver_is_asked_again_after_its_owner_fence() {
    use ReceiverStep::*;
    let served = Some(&"receiver");
    for named in [false, true] {
        assert_eq!(
            receiver_step(None::<char>, None::<&&str>, named, None, None),
            Answer(named)
        );
        assert_eq!(
            receiver_step(Some('f'), None::<&&str>, named, Some(true), Some(true)),
            Answer(false)
        );
    }
    assert_eq!(
        receiver_step(Some('f'), served, false, None, None),
        Answer(false)
    );
    assert_eq!(
        receiver_step(Some('f'), served, true, None, None),
        FenceOwner('f', &"receiver")
    );
    assert_eq!(
        receiver_step(Some('f'), served, true, Some(false), None),
        Answer(false)
    );
    assert_eq!(
        receiver_step(Some('f'), served, true, Some(true), None),
        AskAgain(&"receiver")
    );
    for still in [false, true] {
        assert_eq!(
            receiver_step(Some('f'), served, true, Some(true), Some(still)),
            Answer(still)
        );
    }
}

#[test]
fn only_the_exact_written_row_shows_the_write() {
    let terms = startup_postimage(WrittenStartup {
        agent: "agent",
        owner: "owner",
        sandbox: "sandbox",
        workspace: "workspace",
        worktree: "worktree",
        lease: 9,
        receiver_epoch: Some(4),
    });
    assert_eq!(terms.status, "starting");
    let row = terms.row;
    assert_eq!((row.agent, row.owner), ("agent", "owner"));
    assert_eq!(
        (row.sandbox, row.workspace, row.worktree),
        ("sandbox", "workspace", "worktree")
    );
    assert_eq!((row.lease, row.receiver_epoch), (9, Some(4)));
}

#[test]
fn an_unanswered_commit_counts_only_when_it_is_shown() {
    use UnknownStep::*;
    let asked = [None, Some(false), Some(true)];
    for shown in asked {
        for owned in [false, true] {
            for current in asked {
                let facts = UnknownFacts {
                    written: Some(&"claim"),
                    shown,
                    owned,
                    current,
                };
                let expected = match (shown, owned, current) {
                    (None, _, _) => ReadPostimage(&"claim"),
                    (Some(false), _, _) => Unknown,
                    (Some(true), false, _) => Accept(&"claim"),
                    (Some(true), true, None) => AskReceiver,
                    (Some(true), true, Some(false)) => Unknown,
                    (Some(true), true, Some(true)) => Accept(&"claim"),
                };
                assert_eq!(unknown_startup_step(&facts), expected, "{facts:?}");
                let nothing = UnknownFacts::<&str> {
                    written: None,
                    ..facts
                };
                assert_eq!(unknown_startup_step(&nothing), Unknown);
            }
        }
    }
}
