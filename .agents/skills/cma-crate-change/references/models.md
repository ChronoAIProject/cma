# Check protocols that span calls

TLC checks the finite cases of the TLA+ models registered in the skill. The
same plan names a model when the change affects its input files or covered
Rust code. A change may select several models. Use the full branch check to
run all registered models.

| Model | Compare the change with |
|---|---|
| `agent-op-lease` | Agent and Workspace operations, retries and stale workers |
| `create-allocation` | Creation, allocation, rollback and cleanup |
| `op-lease` | Operation ownership, fencing and publication after takeover |
| `retire` | Retirement, retained dependents and outstanding work |
| `runtime-transition` | Runtime state transitions, permissions and generations |

The [registry](../data/models.json) points to directories under
`api/tests/integration/models/` that the model import supplies separately.
Each registration names an entry `.tla` module, a `coverage.json` source map
and a `cases.json` case list. The runner generates the TLC configuration
from each case. A required model with missing data reports `MODEL-INPUT`.
Compare both the old and new paths when moving a covered function.

Review the guards, effects, atomic writes and assumptions about callers,
clocks, storage and retries, including the receiver. Update the covering cases
when changes affect those terms. Check a named safety or progress property with
TLC, then replay any relevant failing case through the public Rust boundary.
A deliberately broken case must violate its specified property. A witness must
reach its specified target. A timeout or an unrelated failure leaves the check
incomplete.

A TLC result covers the configured steps and bounds. Keep the real Rust
proofs, boundary tests, applicable lock tests and exploration with store
agreement for the product behavior.

## Run and maintain a registered legacy case

From the repository root, set `tool=.agents/skills/cma-crate-change/cma-crate-change`
and `base` to the target commit. Use `"$tool" check --base "$base" --phase models --json`
for diagnosis and `"$tool" check --base "$base" --json` for review. Use
`"$tool" check --push --base "$base" --json` with the previous branch tip
to include deep cases across the registry. Setup verifies the digest of the
TLA+ tools 1.7.4 JAR and checks that it reports TLC 2.19. The runner checks
the JAR digest before use. Each model sets its worker count, JVM heap limit
and per-case timeout. The runner starts one TLC process at a time with
`-seed 1` and `-fp 1`. A variant with a named control runs after that control
passes.

### Source coverage

In `coverage.json`, set `"root": "api/crates"`. Set `sync_commit` to a full,
reachable Git commit that contains the reviewed source. In `crates`, list
the crates from `covers` and any outside `writers` in sorted order. The
optional `writers` object maps each outside Rust file to its item names.
Paths in both fields are relative to `root`. Each covered file lists Rust
items in `functions` and implementation text in `anchors`. Match the scope
and count required by the registration's `anchor_match` mode. The runner
reports missing anchors and unreviewed differences against the source commit.

This example uses a placeholder commit and an illustrative counter crate.

```json
{
  "root": "api/crates",
  "sync_commit": "0000000000000000000000000000000000000000",
  "crates": ["counter"],
  "covers": [
    {
      "file": "counter/src/lib.rs",
      "functions": ["advance"],
      "anchors": [{"function": "advance", "text": "revision = proposal;", "occurrences": 1}]
    }
  ]
}
```

### Cases and controls

In `cases.json`, set `version` to `1` and supply top-level `constants`
and `cases`. Each case sets `specification` or both `init` and `next`.
Optional `check_deadlock` is the string `"TRUE"` or `"FALSE"`. Write constant
values as single-line strings without surrounding whitespace. Supply overrides
for declared constants and select at least one invariant or temporal property.
Give each operator one kind. Use `"expected": null` for a passing case. For a
deliberate violation, set `expected` to the selected operator name, list
the changed constant names in `variants`, and name the matching passing
case in `control`. Use the same TLC directives in the control. Exact matching
requires the same invariant and temporal property lists, with differences
limited to the named variants. Covering matching requires the expected operator
in the same kind and allows the control to broaden other constants only through
mappings in the registry.

This example assumes the module defines `Spec` and uses `Guarded` to enable
the transition guard. The `Monotonic` invariant checks the current revision
against the highest applied proposal.

```json
{
  "version": 1,
  "constants": {"Guarded": "TRUE"},
  "cases": [
    {
      "id": "base/ordered",
      "specification": "Spec",
      "invariants": ["Monotonic"],
      "expected": null
    },
    {
      "id": "break/allow-decrease",
      "specification": "Spec",
      "constants": {"Guarded": "FALSE"},
      "variants": ["Guarded"],
      "invariants": ["Monotonic"],
      "expected": "Monotonic",
      "control": "base/ordered"
    }
  ]
}
```

For a reachability witness, check the negation of the target as an invariant
and expect its named violation when the target is reached. In the JSON receipt,
check the models phase's `evidence.cases`. For each required row, verify that
`ok` is `true`, `case` is the intended case ID, `status` and `rule` match the
expected result, and `states` is a positive distinct-state count. Check the
named `control` has an accepted row before using the dependent result.

The phase uses a temporary run directory. To retain a trace, reproduce the
case and its control with the pinned JAR, the same module and execution
profile. Use `model_inputs.load_cases(root, model)[case_id].config()` to
recover the generated configuration. Use the JVM and TLC arguments in
[the runner](../lib/tlc.py). Save the TLC output locally and replay the
relevant sequence through the Rust boundary.

TLA+ serves design sketches and the registered legacy protocols. New crate
acceptance relies on proofs of its real Rust code, bounded exploration where
needed and real boundary runs. Before replacing a legacy model, cover receiver
state, outside writers, store agreement, deadlines and the applicable progress
assumptions on the real call paths.
