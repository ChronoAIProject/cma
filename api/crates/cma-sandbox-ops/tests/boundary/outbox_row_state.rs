use bson::doc;
use cma_sandbox_ops::{outbox_row_state::*, outbox_row_state_rules::*};
use cma_types::CompensationDebtKind as Kind;

#[test]
fn original_outbox_decoder_routes() {
    assert_eq!(
        observe_native_payload(Kind::HomeStorageRelease, &doc! {"reservation": {}}),
        NativeDebtPayloadRoute::HomeReservation,
    );
    assert_eq!(
        observe_native_payload(
            Kind::HomeStorageRelease,
            &doc! {"reservation": {}, "targets": []}
        ),
        NativeDebtPayloadRoute::HomeGroup,
    );
    assert_eq!(
        observe_native_payload(Kind::CredentialRevoke, &doc! {"mint_op_id": null}),
        NativeDebtPayloadRoute::MintGuard,
    );
    assert_eq!(
        observe_historical_payload(Kind::ChannelUnbind),
        HistoricalDebtPayloadRoute::InvalidChannel,
    );
    assert_eq!(
        observe_historical_payload(Kind::PoolClaimCleanup),
        HistoricalDebtPayloadRoute::InvalidPoolClaim,
    );
    assert_eq!(
        decode_row_targets::<String>(&doc! {"targets": ["second", "first"]}),
        Some(vec!["second".into(), "first".into()]),
    );
    assert_eq!(
        decode_row_targets::<String>(&doc! {"targets": [], "extra": null}),
        None
    );
    assert_eq!(decode_row_targets::<String>(&doc! {"targets": [12]}), None);
    assert_eq!(observe_historical_issuance(&doc! {}), Some(false));
    assert_eq!(
        observe_historical_issuance(&doc! {"legacy_unobserved": true}),
        Some(true)
    );
    assert_eq!(
        observe_historical_issuance(&doc! {"legacy_unobserved": "true"}),
        None
    );
    assert!(matches!(
        observe_historical_key_ids(&doc! {}),
        HistoricalKeyIds::Empty
    ));
    assert!(matches!(
        observe_historical_key_ids(&doc! {"legacy_provider_key_ids": []}),
        HistoricalKeyIds::Decode([])
    ));
    assert!(matches!(
        observe_historical_key_ids(&doc! {"legacy_provider_key_ids": null}),
        HistoricalKeyIds::Invalid
    ));
    let hex = "0123456789abcdef".repeat(4);
    assert_eq!(observe_source_guard(&doc! {}), Some(None));
    assert_eq!(
        observe_source_guard(&doc! {"source_guard": null}),
        Some(None)
    );
    assert_eq!(
        observe_source_guard(&doc! {"source_guard": hex.clone()}),
        Some(Some(hex.as_str()))
    );
    assert_eq!(
        observe_source_guard(&doc! {"source_guard": hex.to_uppercase()}),
        None
    );
    assert_eq!(observe_source_guard(&doc! {"source_guard": 7}), None);
    assert!(observe_historical_mint(&doc! {"request_digest": null}));
    assert!(!observe_historical_mint(&doc! {"legacy_unobserved": true}));
    assert_eq!(
        outbox_row_class(Kind::PoolClaimCleanup, true),
        OutboxRowClass::PoolClaimCleanup
    );
    assert!(debt_resource_kind(Kind::ChannelUnbind, false));
    assert!(!debt_resource_kind(Kind::HomeStorageRelease, false));
}

#[test]
fn outbox_targets_keep_sorted_identity_and_first_refusal() {
    use cma_sandbox_ops::outbox_retire_plan_rules::{
        retirement_guard_lineage, RetirementMintTarget, RetirementOriginIdentity,
        RetirementPlanLink, RetirementResourceKind,
    };

    let records = vec![("b", "second"), ("a", "first"), ("b", "second")];
    let result = normalize_debt_targets(records, |target| Ok::<_, &str>(target.0));
    assert!(matches!(result, Ok(targets) if targets == [("a", "first"), ("b", "second")]));
    let result = normalize_debt_targets(
        vec![("a", "first"), ("a", "wrong"), ("bad", "third")],
        |target| {
            if target.0 == "bad" {
                Err("identity")
            } else {
                Ok(target.0)
            }
        },
    );
    assert!(matches!(result, Err(NormalizedDebtTargetsError::Conflict)));
    let result = normalize_debt_targets(
        vec![("bad", "first"), ("a", "second"), ("a", "wrong")],
        |target| {
            if target.0 == "bad" {
                Err("identity")
            } else {
                Ok(target.0)
            }
        },
    );
    assert!(matches!(
        result,
        Err(NormalizedDebtTargetsError::Identity("identity"))
    ));
    let result =
        normalize_debt_targets(Vec::<(&str, &str)>::new(), |target| Ok::<_, &str>(target.0));
    assert!(matches!(result, Err(NormalizedDebtTargetsError::Empty)));

    let origin = RetirementOriginIdentity {
        kind: RetirementResourceKind::Sandbox,
        resource: "original",
        sandbox: "original",
        owner: "owner",
    };
    assert!(!retirement_guard_lineage(origin, origin, 4, 4, Some(true)));
    assert!(retirement_guard_lineage(origin, origin, 4, 5, Some(true)));
    assert!(!retirement_guard_lineage(
        origin,
        RetirementOriginIdentity {
            owner: "different",
            ..origin
        },
        4,
        5,
        Some(true)
    ));
    let link = RetirementPlanLink {
        operation: "retire",
        fence: 5,
    };
    assert!(!row_link_identity(
        Some("foreign"),
        Some(link),
        "successor",
        link
    ));
    assert!(row_link_identity(
        Some("successor"),
        Some(link),
        "successor",
        link
    ));
    assert!(!row_link_identity(
        Some("successor"),
        Some(RetirementPlanLink { fence: 7, ..link }),
        "successor",
        link
    ));
    assert!(!stored_source_key_matches(None, "original"));
    assert!(stored_source_key_matches(Some("original"), "original"));

    let target = RetirementMintTarget {
        operation: "mint",
        provider: "issuer",
        digest: "actual",
    };
    assert!(!row_mint_included(
        target,
        &[
            None,
            Some(RetirementMintTarget {
                digest: "changed",
                ..target
            })
        ]
    ));
    assert!(row_link_admission(
        true,
        row_mint_included(target, &[None, Some(target)])
    ));
    assert!(!row_link_admission(false, true));
    assert!(!positive_channel_binding_version(0));
    assert!(positive_channel_binding_version(1));
}
