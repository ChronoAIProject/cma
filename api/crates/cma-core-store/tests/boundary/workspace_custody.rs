use cma_core_store::operation_rules::{workspace_claim_rules, workspace_renewal_rules};
use cma_kit_mongo::transactions::CommitResolution;

#[test]
fn removal_acquisition_preserves_decode_refusal_and_absence() {
    use cma_operation_runner::writer::{ClaimRequest, ObservedCustody};
    use cma_sandbox_domain::{
        lease::{ActiveOpLease, MajorOpKind},
        status::WorkspaceStatus,
    };
    use workspace_claim_rules::{
        workspace_removal_claim, WorkspaceRemovalClaim, WorkspaceRemovalClaimError,
    };

    let claim = |now_ms, target_present| WorkspaceRemovalClaim {
        workspace: "wks_1",
        status: WorkspaceStatus::Removing,
        revision: 8,
        target_present,
        request: ClaimRequest {
            holder: "replacement".to_owned(),
            now_ms,
        },
    };
    assert!(matches!(
        workspace_removal_claim::<&str>(Ok(None), claim(180_000, false)),
        Ok(None)
    ));
    assert!(matches!(
        workspace_removal_claim(Err("malformed"), claim(180_000, false)),
        Err(WorkspaceRemovalClaimError::Decode("malformed"))
    ));

    for (now, pinned, expected, origin) in [
        (179_999, false, "workspace:wks_1:remove:8", 1),
        (180_000, false, "workspace:wks_1:remove-after:1", 2),
        (180_000, true, "workspace:wks_1:remove:8", 1),
    ] {
        let incumbent = ActiveOpLease::successor(
            None,
            "workspace:wks_1:remove:8".into(),
            MajorOpKind::RemoveWorkspace,
            "prior".into(),
            0,
        )
        .unwrap();
        let lease = workspace_removal_claim::<&str>(
            Ok(Some((
                incumbent,
                ObservedCustody::Mongo {
                    binding_matches: Some(true),
                    origin_key_present: false,
                },
            ))),
            claim(now, pinned),
        )
        .unwrap()
        .expect("expired incumbent is claimable");
        assert_eq!(lease.op_id, expected);
        assert_eq!(lease.originating_fence(), origin);
        assert_eq!(lease.owner_member, "replacement");
    }
}

#[test]
fn renewal_grants_only_a_confirmed_write() {
    use workspace_renewal_rules::{
        workspace_renewal_action as action, WorkspaceRenewalAction as Action,
        WorkspaceRenewalObservation as Observation,
    };
    type Seen = Observation<&'static str, &'static str, &'static str, &'static str, &'static str>;

    assert_eq!(
        action(Seen::ParentCoverage(true)),
        Action::VerifyScopedAuthority
    );
    assert_eq!(action(Seen::ParentCoverage(false)), Action::FenceParent);
    assert_eq!(
        action(Seen::ParentFence(Ok(false))),
        Action::Abort(Ok(None))
    );
    assert_eq!(action(Seen::ParentFence(Ok(true))), Action::ReadClaim);
    assert_eq!(
        action(Seen::ScopedAuthority(Err("stale"))),
        Action::Abort(Err("stale"))
    );
    assert_eq!(action(Seen::ScopedAuthority(Ok(()))), Action::ReadClaim);
    for short in [false, true] {
        assert_eq!(
            action(Seen::Claim {
                identity: Ok("claim"),
                numbered: Some("same numbered lease"),
                short
            }),
            Action::RenewNumbered("same numbered lease", "claim")
        );
    }
    assert_eq!(
        action(Seen::Claim {
            identity: Ok("claim"),
            numbered: None,
            short: true
        }),
        Action::RenewLegacyGrant("claim")
    );
    assert_eq!(
        action(Seen::Claim {
            identity: Ok("claim"),
            numbered: None,
            short: false
        }),
        Action::RenewLegacyExpiry("claim")
    );
    assert_eq!(action(Seen::Write(Ok(None))), Action::Abort(Ok(None)));
    assert_eq!(
        action(Seen::Write(Err("write"))),
        Action::Abort(Err("write"))
    );
    assert_eq!(
        action(Seen::Write(Ok(Some("grant")))),
        Action::Commit("grant")
    );
    for (outcome, expected) in [
        (CommitResolution::Committed, Action::Grant("grant")),
        (
            CommitResolution::Retry("conflict"),
            Action::Retry("conflict"),
        ),
        (
            CommitResolution::Unknown("lost reply"),
            Action::Unavailable("lost reply"),
        ),
        (
            CommitResolution::Failed("server"),
            Action::Unavailable("server"),
        ),
    ] {
        assert_eq!(
            action(Seen::Commit {
                grant: "grant",
                outcome
            }),
            expected
        );
    }
}
