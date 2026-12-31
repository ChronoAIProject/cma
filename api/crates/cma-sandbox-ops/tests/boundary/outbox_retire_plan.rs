use std::{cell::RefCell, collections::BTreeSet};

use bson::{doc, Document};
use cma_sandbox_ops::{outbox_retire_plan::*, outbox_retire_plan_rules::*};
use cma_types::{CompensationDebtKind, OutboxStatus};

#[derive(Clone, Copy)]
struct Origin {
    operation: &'static str,
    fence: u64,
}

enum Intent {
    Credential(Vec<&'static str>),
    Channel,
}

struct Recorder {
    calls: RefCell<Vec<&'static str>>,
    status: OutboxStatus,
    state: ObservedMintGuard<'static>,
    preempted: bool,
}

impl Recorder {
    fn record(&self, event: &'static str) {
        self.calls.borrow_mut().push(event);
    }
}

impl RetirementDebtPlanPort for Recorder {
    type Origin = Origin;
    type Guard = Origin;
    type GuardState = ();
    type Target = &'static str;
    type Intent = Intent;
    type Debt = String;
    type Authority = String;
    type Error = &'static str;

    fn validate_origin(&self, _: &Origin) -> Result<(), Self::Error> {
        self.record("validate");
        Ok(())
    }

    fn identity<'a>(&self, _: &'a Origin) -> RetirementOriginIdentity<'a> {
        RetirementOriginIdentity {
            kind: RetirementResourceKind::Sandbox,
            resource: "sandbox",
            sandbox: "sandbox",
            owner: "owner",
        }
    }

    fn lease(&self, _: &Document, _: &Origin) -> Result<(), Self::Error> {
        self.record("lease");
        Ok(())
    }

    fn retirement_phase(&self, _: &Document) -> Result<(), Self::Error> {
        self.record("phase");
        Ok(())
    }

    fn guard_origin<'a>(&self, guard: &'a Origin) -> &'a Origin {
        guard
    }

    fn guard_debt_key<'a>(&self, _: &'a Origin) -> &'a str {
        "guard-key"
    }

    fn guard_mint_key<'a>(&self, _: &'a Origin) -> &'a str {
        "mint-op"
    }

    fn write_fence(&self, origin: &Origin) -> u64 {
        origin.fence
    }

    fn link<'a>(&self, origin: &'a Origin) -> RetirementPlanLink<'a> {
        RetirementPlanLink {
            operation: origin.operation,
            fence: origin.fence,
        }
    }

    fn guard_row(&self, _: &Origin, _: &Document) -> Result<(), Self::Error> {
        self.record("guard");
        Ok(())
    }

    fn debt_reference(&self, origin: &Origin) -> String {
        origin.operation.to_owned()
    }

    fn reference_key<'a>(&self, debt: &'a String) -> &'a str {
        debt
    }

    fn original_mint(&self, _: &Document, _: &Origin) -> Result<Option<&'static str>, Self::Error> {
        self.record("mint");
        Ok(Some("exact digest"))
    }

    fn original_status(&self, _: &Document) -> Result<OutboxStatus, Self::Error> {
        self.record("status");
        Ok(self.status)
    }

    fn original_state(&self, _: &Document) -> Result<(), Self::Error> {
        self.record("state");
        Ok(())
    }

    fn state<'a>(&self, _: &'a ()) -> ObservedMintGuard<'a> {
        match self.state {
            ObservedMintGuard::Unresolved => ObservedMintGuard::Unresolved,
            ObservedMintGuard::ClearedOnSuccess => ObservedMintGuard::ClearedOnSuccess,
            _ => unreachable!("fixture only records unresolved and cleared guards"),
        }
    }

    fn mint_target<'a>(&self, target: &'a &'static str) -> Option<RetirementMintTarget<'a>> {
        Some(RetirementMintTarget {
            operation: "mint-op",
            provider: "issuer",
            digest: target,
        })
    }

    fn preempted(&self, _: &Document) -> Result<bool, Self::Error> {
        self.record("preemption");
        Ok(self.preempted)
    }

    fn successor_link(
        &self,
        retirement: RetirementPlanLink<'_>,
        key: &str,
    ) -> Result<Document, Self::Error> {
        self.record("link");
        assert_eq!(
            (retirement.operation, retirement.fence, key),
            ("retire", 7, "retire")
        );
        Ok(doc! {"retire":"retire"})
    }

    fn existing_successor<'a>(
        &self,
        row: &'a Document,
    ) -> Result<Option<&'a Document>, Self::Error> {
        self.record("existing successor");
        Ok(row.get_document("retirement_successor").ok())
    }

    fn set_successor(&self, _: &Origin, link: Document) -> Result<DebtWriteOp, Self::Error> {
        self.record("set successor");
        assert_eq!(link, doc! {"retire":"retire"});
        Ok(DebtWriteOp::UpdateMatchedOne {
            filter: doc! {"status":"settled"},
            update: link,
        })
    }

    fn resolve_guard(
        &self,
        _: &Origin,
        _: &Document,
        link: RetirementPlanLink<'_>,
        key: &str,
        resolution: FreshGuardResolution,
    ) -> Result<DebtWriteOp, Self::Error> {
        self.record("resolve");
        assert_eq!((link.operation, link.fence, key), ("retire", 7, "retire"));
        assert!(matches!(resolution, FreshGuardResolution::Transferred));
        Ok(DebtWriteOp::UpdateMatchedOne {
            filter: doc! {"status":"guard_pending"},
            update: doc! {"resolution":"transfer"},
        })
    }

    fn authorize(&self, _: &Document, _: &Origin, _: &Intent) -> Result<(), Self::Error> {
        self.record("authorize");
        Ok(())
    }

    fn kind(&self, intent: &Intent) -> CompensationDebtKind {
        match intent {
            Intent::Credential(_) => CompensationDebtKind::CredentialRevoke,
            Intent::Channel => CompensationDebtKind::ChannelUnbind,
        }
    }

    fn key(&self, _: &Origin, kind: CompensationDebtKind) -> String {
        kind.as_str().to_owned()
    }

    fn credential_intent(&self, targets: Vec<&'static str>) -> Intent {
        Intent::Credential(targets)
    }

    fn pending_doc<F: FnOnce(Vec<&'static str>) -> String>(
        &self,
        _: &Origin,
        intent: &Intent,
        source_guard: Option<&str>,
        now_ms: i64,
        seal: Option<F>,
    ) -> Result<Document, Self::Error> {
        assert_eq!(now_ms, 17);
        match intent {
            Intent::Credential(targets) => {
                self.record("insert credential");
                assert_eq!(targets, &["exact digest"]);
                let seal = seal.map(|seal| seal(targets.clone()));
                Ok(
                    doc! {"kind":"credential", "source": source_guard.unwrap_or(""), "sealed": seal.unwrap_or_default()},
                )
            }
            Intent::Channel => {
                self.record("insert channel");
                assert!(seal.is_none());
                Ok(doc! {"kind":"channel"})
            }
        }
    }

    fn refuse(&self, error: RetirementPlanError) -> Self::Error {
        match error {
            RetirementPlanError::InvalidResource => "resource",
            RetirementPlanError::Superseded => "superseded",
            RetirementPlanError::InvalidLineage => "lineage",
            RetirementPlanError::Duplicate => "duplicate",
            RetirementPlanError::MissingSuccessfulMint => "missing mint",
        }
    }
}

#[test]
fn retirement_plan_admits_only_the_recorded_guard_and_fence() {
    let old = Origin {
        operation: "original",
        fence: 6,
    };
    let new = Origin {
        operation: "retire",
        fence: 7,
    };
    let parent = doc! {"_id":"sandbox", "owner_slot_released":true};
    let row = doc! {};
    let known = BTreeSet::new();
    let context = || cma_core_store::outbox_debt_storage::RetireDebtPlanContext {
        parent: Some(&parent),
        guard_row: Some(&row),
        known_debt_ids: Some(&known),
    };

    let port = Recorder {
        calls: RefCell::default(),
        status: OutboxStatus::GuardPending,
        state: ObservedMintGuard::Unresolved,
        preempted: false,
    };
    let plan = plan_mint_guard_transfer(
        &port,
        &old,
        &new,
        &["exact digest"],
        17,
        context(),
        None::<fn(Vec<&str>) -> String>,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.debts, ["original", "retire"]);
    assert_eq!(plan.inserted_keys, BTreeSet::from([String::from("retire")]));
    assert!(
        matches!(plan.ops.as_slice(), [DebtWriteOp::Insert(insert), DebtWriteOp::UpdateMatchedOne { filter, update }]
        if insert == &doc! {"kind":"credential","source":"guard-key","sealed":""}
        && filter == &doc! {"status":"guard_pending"} && update == &doc! {"resolution":"transfer"})
    );
    assert_eq!(
        *port.calls.borrow(),
        [
            "validate",
            "lease",
            "phase",
            "guard",
            "mint",
            "status",
            "state",
            "preemption",
            "insert credential",
            "resolve"
        ]
    );

    port.calls.borrow_mut().clear();
    let invalid = plan_mint_guard_transfer(
        &port,
        &old,
        &new,
        &["wrong digest"],
        17,
        context(),
        None::<fn(Vec<&str>) -> String>,
    );
    assert!(matches!(invalid, Err("duplicate")));
    assert_eq!(
        *port.calls.borrow(),
        ["validate", "lease", "phase", "guard", "mint", "status", "state"]
    );

    port.calls.borrow_mut().clear();
    let longer = Origin {
        operation: "retire",
        fence: 9,
    };
    let invalid = plan_mint_guard_transfer(
        &port,
        &old,
        &longer,
        &[],
        17,
        context(),
        None::<fn(Vec<&str>) -> String>,
    );
    assert!(matches!(invalid, Err("superseded")));
    assert_eq!(port.calls.borrow().last(), Some(&"preemption"));

    port.calls.borrow_mut().clear();
    let pending = plan_pending_retirement(
        &port,
        &new,
        &[Intent::Channel, Intent::Credential(vec!["exact digest"])],
        17,
        context(),
        &known,
        Some(|targets: Vec<&str>| targets.join(":")),
    )
    .unwrap()
    .unwrap();
    assert!(
        matches!(pending.as_slice(), [DebtWriteOp::Insert(channel), DebtWriteOp::Insert(credential)]
        if channel == &doc! {"kind":"channel"} && credential == &doc! {"kind":"credential", "source":"", "sealed":"exact digest"})
    );
    assert_eq!(
        *port.calls.borrow(),
        [
            "validate",
            "lease",
            "authorize",
            "authorize",
            "insert channel",
            "insert credential"
        ]
    );
}
