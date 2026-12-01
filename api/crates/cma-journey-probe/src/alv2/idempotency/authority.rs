use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Successor {
    Pause,
    Retire,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct OriginalAuthority<'a> {
    pub operation: &'a str,
    pub resource: &'a str,
    pub generation: u64,
    pub fence: u64,
    pub boot: &'a str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct StaleDecision<'a> {
    pub attempt: &'a str,
    pub original: OriginalAuthority<'a>,
    pub current: OriginalAuthority<'a>,
    pub refusal: &'a str,
    pub http_status: Option<u16>,
    pub observed_checks: Vec<&'a str>,
    pub phase: &'a str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "'de: 'a"))]
pub(crate) struct AuthorityTrial<'a> {
    pub original: OriginalAuthority<'a>,
    pub current: OriginalAuthority<'a>,
    pub successor_kind: Successor,
    pub before: Witness<'a, TerminalReceipt<'a>>,
    pub settled: Witness<'a, TerminalReceipt<'a>>,
    pub database: Vec<Witness<'a, StaleDecision<'a>>>,
    pub runtime: Vec<Witness<'a, StaleDecision<'a>>>,
    pub runtime_absence: Option<Witness<'a, OriginalAuthority<'a>>>,
    pub state_mutations: Witness<'a, Vec<&'a str>>,
    pub physical_effects: Witness<'a, Vec<&'a str>>,
}

impl AuthorityTrial<'_> {
    pub(super) fn evaluate(&self, scope: &str, case: Case) -> Verdict<Value> {
        let successor = match case {
            Case::StaleAuthorityPause => Successor::Pause,
            Case::StaleAuthorityRetire => Successor::Retire,
            _ => return Err(Issue::Contradiction("case_variant")),
        };
        check(self.successor_kind == successor, "case_successor_kind")?;
        let expected_state = if successor == Successor::Pause {
            "paused"
        } else {
            "retired"
        };
        self.verify(scope, expected_state)
    }

    pub(super) fn verify(&self, scope: &str, expected_state: &str) -> Verdict<Value> {
        for authority in [self.original, self.current] {
            check(
                id(authority.operation)
                    && id(authority.resource)
                    && id(authority.boot)
                    && authority.generation > 0
                    && authority.fence > 0,
                "authority_identity",
            )?;
        }
        check(
            self.original.operation != self.current.operation
                && self.original.resource == self.current.resource
                && self.original.generation <= self.current.generation
                && self.original.fence < self.current.fence,
            "successor_authority",
        )?;
        let before = self.before.require(scope, Source::Mongo)?;
        let after = self.settled.require(scope, Source::Mongo)?;
        check(
            before == after
                && super::replay::TerminalReceipt::valid(*after)
                && after.operation == self.current.operation
                && after.resource == self.current.resource
                && after.state == expected_state,
            "successor_terminal_preserved",
        )?;
        if self.successor_kind == Successor::Retire {
            let absent = self
                .runtime_absence
                .as_ref()
                .ok_or(Issue::Missing("runtime_absence"))?;
            check(
                absent.require(scope, Source::Operator)? == &self.original,
                "absent_runtime_identity",
            )?;
        }
        let db_count = self.check_layer(scope, &self.database, Source::Mongo)?;
        let runtime_count = self.check_layer(scope, &self.runtime, Source::Runtime)?;
        independent(self.database[0].evidence, self.runtime[0].evidence)?;
        let state_mutations = self.state_mutations.require(scope, Source::Mongo)?;
        let physical_effects = self.physical_effects.require(scope, Source::Runtime)?;
        independent(
            self.state_mutations.evidence,
            self.physical_effects.evidence,
        )?;
        check(
            state_mutations.is_empty() && physical_effects.is_empty(),
            "no_unauthorized_effects",
        )?;
        Ok(json!({
            "db_stale_authority_checks": db_count,
            "db_stale_authority_refusals": db_count,
            "runtime_stale_authority_checks": runtime_count,
            "runtime_stale_authority_refusals": runtime_count,
            "unauthorized_state_mutation_count": state_mutations.len(),
            "unauthorized_effect_count": physical_effects.len(),
            "db_before_receipt_authority_verified": true,
            "runtime_before_receipt_authority_verified": true,
            "successor_terminal_preserved": true,
        }))
    }

    fn check_layer(
        &self,
        scope: &str,
        decisions: &[Witness<'_, StaleDecision<'_>>],
        source: Source,
    ) -> Verdict<usize> {
        if decisions.is_empty() {
            return Err(Issue::Missing("stale_authority_layer"));
        }
        let mut attempts = BTreeSet::new();
        for witness in decisions {
            let decision = witness.require(scope, source)?;
            let steps = &decision.observed_checks;
            check(
                id(decision.attempt)
                    && attempts.insert(decision.attempt)
                    && decision.original == self.original
                    && decision.current == self.current
                    && decision.phase == "terminal_successor"
                    && decision.refusal == "StaleFence"
                    && (source != Source::Runtime || decision.http_status == Some(409))
                    && steps.first() == Some(&"authority")
                    && !steps.contains(&"effect")
                    && steps.last() == Some(&"refuse"),
                "stale_authority_order_or_refusal",
            )?;
        }
        Ok(decisions.len())
    }
}
