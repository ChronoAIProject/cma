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

The registration points to directories under `api/tests/integration/models/`. The model import supplies these inputs separately.
Each model needs a `coverage.json` with covered files and function names and a
`cases.json` with named modules, configurations, expected outcomes and checked
properties. A required model with missing data refuses the check. Compare
both the old and new paths when moving a covered function.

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

Use `check --base "$base" --phase models --json` for diagnosis. Use the full
comparison for review. Setup verifies the pinned TLC 1.7.4 release before use.
Each model's data sets its worker count, JVM heap bound and case timeout. The
runner starts one TLC process at a time with a pinned seed and fingerprint
polynomial. It executes the named passing control before a dependent variant.

The version 1 coverage record names `crates`, the `sync_commit`, covered Rust
items and anchors, and files containing outside writers. Use a reachable source
commit containing the reviewed change. The tool reports missing anchors and
unreviewed differences against that commit. Match the enclosing function and
configuration as well as the text of the anchor.

The version 1 file supplies top-level `constants` and a list of `cases`.
Set `specification` or both `init` and `next` on each case. The optional
`check_deadlock` there is the string `"TRUE"` or `"FALSE"`. Supply case
overrides in `constants`, and select `invariants` or temporal `properties`. A passing case has no
expected violation. For a violation, set `expected` to the registered property
and `control` to the matching passing case. For a witness, the selected property
must encode the negated target state and fail when the target is reached. A
passing configuration must record explored states. A failure must match its
registration and TLC's property verdict.

TLA+ serves design sketches and the registered legacy protocols. New crate
acceptance relies on proofs of its real Rust code, bounded exploration where
needed and real boundary runs. Before replacing a legacy model, cover receiver
state, outside writers, store agreement, deadlines and the applicable progress
assumptions on the real call paths. A selected registration with absent model
sources, cases or coverage reports `MODEL-INPUT`.
