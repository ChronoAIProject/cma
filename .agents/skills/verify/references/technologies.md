# Choosing and running the checks

- [Commands and evidence](#commands-and-evidence)
- [Installed tools](#installed-tools)
- [Development checks](#development-checks)
- [Verification by behavior](#verification-by-behavior)
- [Register a test that uses a scheduler](#register-a-test-that-uses-a-scheduler)
- [Existing protocol models](#existing-protocol-models)

## Commands and evidence

From the repository root set `tool=.agents/skills/verify/verify`.
Set `base` to the full commit ID of the target before your edit and `package`
to the Cargo package name. Replace the other example variables with the
caller, compiler identity, control name, diagnostic code or phase from your
change. Use `new_package` for a new crate name and `review_file` for an external
[independent review file](verus.md#register-a-rule-and-its-controls). Use a
clean checkout for a reproducible comparison.

| Task | Command | Inspect |
|---|---|---|
| Prepare | `"$tool" setup` | Tool versions and digest checks. Stop on any installation error. |
| Place code | `"$tool" charter --crate "$package"` | Read both implementation sections. Add `--docs` to render the charter. |
| Place a call | `"$tool" who-may-use --crate "$package" --caller "$caller"` | Check both caller sections and the named alternative. Omit `--caller` for the list. |
| Plan | `"$tool" plan --base "$base" --json` | Check selected packages, files, functions, requirements and review items. Planning can compile the selected packages to identify functions. It awards no verification credit. |
| Start a crate | `"$tool" scaffold crate --crate "$new_package"` | Supply the four charter sections, manifest, workspace membership and permitted edges. |
| Start a rule | `"$tool" scaffold function --crate "$package" --function "$function" --control "$control"` | Use the full item identity. Fill the contract, clients, patches and tests before running the check. |
| Compare | `"$tool" check --base "$base" --json` | In comparisons `--crate "$package"` adds a package. It preserves the affected set. |
| Refresh coverage | `"$tool" check --base "$base" --write` | Only the proofs phase accepts `--write` in a diagnostic run. Inspect the generated diff and rerun without `--write`. |
| Diagnose | `"$tool" check --base "$base" --phase "$phase" --json` | This requests a single diagnostic phase. Exploration also runs registered store prerequisites. A diagnostic cannot establish a full comparison. |
| Inspect one package | `"$tool" check --base "$base" --only-crate "$package" --phase inventory --json` | For this read-only diagnostic, the base may be a commit or a Git tree. Choose `inventory`, `proofs`, `boundary-tests` or `review`. Omit the phase for `plan`. Run the full comparison against a commit before review. |
| Check a branch | `"$tool" check --push --base "$base" --json` | Use the prior tip. Run the full tree, including registered models. Mutation runs in comparisons and acceptance. |
| Assess a package | `"$tool" check --accept --crate "$package" --review-input "$review_file" --json` | Require complete coverage, every applicable suite, full mutation and separate independent review. |
| Understand a refusal | `"$tool" explain "$code"` | Apply the stated fix and repeat the same command. |
| Change this tool | `"$tool" self-test` | Inspect both accepted and refused fixtures. |

`plan` also accepts the push and acceptance selectors. A successful plan exits
0 even if it lists review items. An unsuccessful plan exits 1. For `check`,
0 means the requested scope passed, 1 means a failure, and 3 means review
remains after the checks pass. A failure takes precedence. Inspect the scope,
each phase's status and evidence, including skipped or unexecuted work.
Acceptance can take `--base "$base"` for historical rule and source comparisons.
Its image list follows the accepted crate's production consumers.
Preserve revisions, features, actual test names, bounds, seeds, assumptions
and any failing path with the review. Keep run logs outside source control.

## Installed tools

Use native Linux x86-64 or macOS arm64 with a POSIX shell, Git, rustup, a C
compiler (cc), curl, tar and unzip. If `CMA_PYTHON` is set, the launcher
uses it first. An empty value or a failed Python 3.11.4 minimum check
causes a `TOOL-PIN` refusal. With `CMA_PYTHON` unset, the launcher
tries checkout-local CPython 3.14.11 first, then searches the host for
Python 3.11.4 or later. Only `setup` can download the pinned Python. The
bootstrap uses mktemp and either sha256sum or shasum to check the
digest in the [entry executable](../verify).
Setup needs network access and space for checkout-local Cargo and rustup homes.
See [the tool pins](../data/tool-pins.json) for the remaining artifacts and SHA-256 digests.
Repeat setup after changing the pins. Verify both cold and repeat installs.

| Tool | How setup supplies it | Use |
|---|---|---|
| Python 3.11.4 or later | Existing runtime or digest-checked CPython 3.14.11 from python-build-standalone | Launcher, planning, check orchestration and self-test |
| Rust 1.96.1 | rustup with rustfmt and Clippy | Locked workspace builds and tests |
| Rust 1.100.1 | rustup | Verus dependencies, compiler inventory, proof witnesses and tool builds |
| Rust nightly-2026-11-12 | rustup with rust-src and rust-analyzer | Public rustdoc JSON format 61, reference probes and Rust syntax |
| Verus 0.2026.12.20.7c69201 | Digest-checked Verus release | Compiler inventory and proofs on Rust code |
| Z3 4.16.0 | Solver bundled in the Verus release | Solve Verus proof obligations |
| cargo-nextest 0.9.151 | `release` on both hosts | Test selection and execution evidence |
| cargo-mutants 27.1.0 | `release` on Linux x86-64, `source` on macOS arm64 | Apply one mutation per run |
| cargo-public-api 0.53.0 | `source` on both hosts | Compare exported items |
| cargo-semver-checks 0.52.0 | `release` on both hosts | Check compatibility of contracts |
| cargo-deny 0.20.2 | `release` on both hosts | Inspect dependency policy. Count only an explicit policy run. |
| Temurin JRE 21.0.13.1+2 | Digest-checked JRE | Run the TLA+ tools JAR |
| TLA+ tools 1.7.4 | Digest-checked JAR | Execute TLC 2.19 on registered models |

A `release` binary is digest-checked. A `source` build uses Cargo's pinned
package version and `--locked`. Supply the database for agreement tests
separately. Add a required test library through the owning package's test
configuration, review the dependency and license, and include its resolved
lockfile change.

## Development checks

**Selection.** Run `plan` before editing and after your changes. Git, Python
and Cargo metadata identify changed inputs and reverse dependencies before
any check phase, including packages that use the code in tests. Check the
non-Cargo input map for programs and fixtures read by other packages. Inspect
resolved lockfile changes. A new, removed, untracked, mode-changed, shared
or unowned input can expand selection to the workspace. Treat empty
comparisons and uncertain ownership conservatively. Image names in the plan
describe build selection.
The local Rust check does not publish images.

**Dependency policy.** After setup, run the pinned cargo-deny separately from
OpenChrono's local checks. Start at the repository root. The command uses the
Cargo cache and toolchains populated by setup.

```sh
# example: dependency-policy
cd api
tools="$PWD/target/openchrono/tools"
PATH="$tools/bin:$PATH" CARGO_HOME="$tools/cargo" RUSTUP_HOME="$tools/rustup" \
    RUSTUP_TOOLCHAIN=1.96.1 \
    "$tools/bin/cargo-deny" --locked --all-features check bans
```

The `[bans]` policy in `api/deny.toml` warns on multiple versions of a crate,
denies wildcard versions and allows wildcard path dependencies. Record the
tool version, command, policy and result. Use the architecture check for
workspace dependency direction. Cargo-deny's advisories, licenses and
sources checks are separate from `cargo-deny check bans`.

**Boundaries.** In `boundaries` compare normal, build, development and
target-specific edges with the charters and the cma-ci policy in
`.github/cma-ci/policy/architecture.toml`. A draft or incomplete charter
needs its real public assignments and allowed callers. Use `cargo tree` for
each service's default features, rust-analyzer syntax for names, Clippy for
configured disallowed paths, and compiler references to identify likely
consumers. Verify the Cargo target and feature configuration before counting
a reference as production use.
For example, a shared API used by one service's product and the other
service's tests belongs with the first service. Review generated code,
aliases and configurations the probe cannot resolve.

Compare exported library paths with rustdoc JSON and cargo-public-api.
The comparison omits blanket implementations. With a base, check contract
compatibility with cargo-semver-checks and investigate removals separately.
An unchanged type can still change behavior. Review changes to shared
exports, responsibilities and dependency edges. See [placement](placement.md).

**Inventory.** In `inventory`, use rustc and rustdoc identities for private,
nested, expanded and trait items. The proof inventory uses the native
default-feature library and binary targets from locked Cargo resolution.
The tool matches Cargo's compiler artifacts to the fingerprints of the
selected units. This keeps normal dependencies separate from build-script
dependencies, including when they use different features. It uses rustc's
expansion data to distinguish derived methods from handwritten methods.
For the decision check, it joins method calls to typed compiler call targets
and checks the body of a local inherent getter before treating the call as a
projection. The method spelling supplies no evidence. Trait dispatch, calls
whose bodies are unavailable, and receiver adjustments that invoke user code
keep the decision check in force. A match qualifies as a tag projection only
when the compiler shows an explicit literal tag for every unit variant and
the function runs no other computation, guard or destructor.

For an additional target-specific inventory, set `CARGO_BUILD_TARGET` to
one built-in target triple matching the build. A target set only in Cargo
configuration can differ from the platform filter. Keep the native run as
the reference. The inventory supports effective Rust flags for `--cfg`
and `--check-cfg`. Cargo checks the complete configuration. The compiler
replay forwards the active cfg values and build-script settings. Other
effective Rust flags stop the inventory with `INV-COMPILER`. Check the
project and environment settings and record the unsupported configuration.
Do not count a run with different flags as verification of that build.

For crates using `verus_keep_ghost`, Verus also extracts its intermediate
representation with `--no-verify --log vir`.
Cargo's all-target and all-feature compile checks and nextest provide
separate build and test evidence. Review trait declarations and derived
public behavior at the boundary. Record the configurations that cover
conditional bodies and inspect any code outside the proof inventory.

**Review.** In `review`, inspect changes to rules, labels, client assertions,
tests and acceptance records against the base. A person checks intent and each
charter line marked for judgment.

**Product.** In `product`, run `cargo fmt --all --check` and check changed
`*_spec.rs` files and Rust files under each package's `formal/client/` with the
pinned rustfmt. The extra check uses the Cargo target edition, skips child
modules and reports differences without writing files. A push includes all
tracked proof inputs and acceptance includes those of the accepted package.
Keep those files available in the checkout. A missing tracked file stops
the scan. A staged deletion has no file to format.
Detached clients use the library target's edition when present. A detached
specification requires the package's product targets to agree on an edition.
Then run the selected locked Cargo checks. Inspect the all-target, all-feature
check and Clippy results separately from the normal build, cargo-nextest and
rustdoc tests. Default-feature tests leave other feature combinations untested.
Add the features needed by each registered test. An ordinary build also checks
code omitted from test binaries.

## Verification by behavior

### 1. Prove the rule on the implementation

Use `proofs` for every decision. Verus runs with `--no-cheating` and
`--rlimit 40`. State the result for all allowed inputs, including ties,
error precedence and unchanged state. If the proof relies on a store,
clock or caller contract, state it explicitly and test the wrapper that
supplies it. Use a library target for verified decisions and open
witnesses so an external crate can call them. Keep a binary's I/O at the
edge. Use a client in the crate and a separate importer.

For example, suppose a rule accepts 1 through 32 printable ASCII bytes
without spaces. Check the inclusive endpoints `0x21` and `0x7e`, reject
`0x20` and `0x7f`, and try lengths 0, 1, 32 and 33. Change the body
bound from `<= 32` to `< 32` and require a postcondition failure. Restore
the body. Change the specification's upper byte bound from `<= 126` to
`< 126`. A client that calls the function with `[33, 126]` and asserts
acceptance must fail at that assertion. Check each edit against its own
registered site.
The registered function must also appear in the failed-function report.
A parse error, incomplete verifier output or resource limit anywhere in the
run leaves the control untested. A complete run can report other logical
proof failures alongside the registered failure. Open postcondition checks
require the registered function to be the only failed function.
Rerun with `"$tool" check --base "$base" --crate "$package" --phase proofs --json`.
See [Verus](verus.md).

### 2. Explore orders of calls

Register `exploration` for rules spanning calls, workers, retries or
restarts. The phase runs the registered test targets with cargo-nextest.
Drive the real step functions with breadth-first search. Compare
full states for equality, retain predecessors and replay the shortest
failure. Record workers, action choices, data bounds, time advances,
depth and progress assumptions. Report whether the queue emptied or the
search reached a limit. A bounded run cannot prove eventual completion.

For a storage-backed rule, first use `agreement` to run the same registered
cases with cargo-nextest against the in-memory implementation and an
isolated real MongoDB instance. Check the Rust driver version in
`api/Cargo.lock` for the revision under test. Use `plan` to
identify open agreement requirements in the shared registry.
Use synthetic records. Compare returned results, effects and persisted
records after reopening. For two writers based on one revision require
one winner and its exact stored value. Try a stale write, a deadline tie
and a restart. A control that accepts both writers must be detected.
Record server version, topology, clock source and restart procedure.
Select a topology that supports the production operations. For transactions
use a replica set or compatible sharded deployment. A standalone server
cannot establish transactional agreement. A clean reopen on one node
leaves failover and lost acknowledgments open. Exercise the actual storage
implementation used by the search and its production counterpart.
Keep the store assumptions explicit in the proof.

For an optional comparison with full-state breadth-first search, consider
**Stateright 0.31.0**. Implement `Model::actions` and `Model::next_state`
using the same action generator and real step functions. For example,
apply proposals 1 and 2 once each, starting at 0, keeping the larger
revision. The revision and remaining proposals give four reachable states.
Register an `always` property that the revision equals the largest proposal
applied so far. Replacing the maximum with the last proposal makes the path
`2 → 1` end at 1 and violate the property. Replay the actions through the
real step functions. Use full-state equality for acceptance because
Stateright uses 64-bit visited-state fingerprints. State the finite bounds
and fairness assumptions, especially for `eventually` on cyclic graphs.
Rerun with `"$tool" check --base "$base" --crate "$package" --phase exploration --json`.
This also runs registered agreement prerequisites. See [exploration](exploration.md).

### 3. Exercise real execution and scheduling

Run `boundary-tests` through the public interface. Check exact results,
error order and durable effects. Match passing nextest records to the
package, test binary and case. A filtered, ignored, failed or merely
listed test earns no credit. Run doctests separately.

In `mutation`, cargo-mutants reads paths relative to the Cargo workspace
from the `--in-diff` file and uses cargo-nextest 0.9.151 to run the selected tests.
At acceptance run it over the whole crate with the declared operators.
Inspect function bodies replaced with fixed values, replaced binary
operators, removed unary operators, removed match arms with a fallback,
guards forced to true or false, and struct literal fields removed where
a default supplies them.
`MUT-STATIC` refuses mutation skips. `MUT-QUARANTINED` refuses the campaign
when the selected replacements include a binary operator changed to `*=`.
Separate compiler refusals from failures detected by tests. A generated body
with a missing constructor can use a [registered fixed value](mutation-values.md)
with its own build and external test evidence. Investigate a zero
selection for a changed body, survivor, timeout or memory stop. An
independent reviewer also changes literals, removes writes, alters
serialization and reorders checks where appropriate. Compare each edit
with a passing baseline and a restored run. See
[boundary test classes](boundary-test-classes.md).

For scheduling rules, register the applicable harness under `locks`.
This phase runs the registered tests and controls with cargo-nextest.
Keep the same transition logic in the ordinary and instrumented builds.
The table gives illustrative library versions for the examples below.

| Library | Choose it for | Scope of the result |
|---|---|---|
| Loom 0.7.3 | A small lock, fence, notification or atomic protocol | Use Loom primitives and thread creation for the operations under study. Ordinary Tokio locks remain opaque. Weak compare-exchange is modeled as strong. State the schedule bounds. |
| Shuttle 0.9.12 | Cancellation, queued work and async races | Supply the scheduler, futures, shared primitives and yield points. Fix the seed and iteration limit. Keep the failing schedule for replay. Samples can repeat and modeled atomics use sequential consistency. |
| Turmoil 0.7.2 | Delayed messages, lost replies, restart or reconnect across hosts | Inject simulated listeners, sockets and time. Record the seed, latency, hosts and virtual duration. Disk effects, OS randomness and local lock schedules need separate checks. |

An illustrative dependency or a passing standalone example establishes
neither a checked-in workspace suite nor a product execution. Check the
versions resolved for your revision in `api/Cargo.lock`. Check transitive
dependencies before adding a version. Multiple resolved versions of
one package trigger the warning configured
in `api/deny.toml`.

Inspect the checkout’s `api/formal/checks.json`, the crate’s
`formal/checks.json` and applicable integration registrations. Use `plan`
to see what the selection requires and which rules still need a suite.
When moving a registration, keep its ID, phase, package, target, owners,
features, tests, controls and storage prerequisites. Keep each requirement
with its owner and rule text. Fill an empty check list with the suite IDs
that satisfy it. Removing a suite and its requirement together still leaves
the original obligation due when comparing against the base.
Count a suite when the full check receipt shows every registered case and
control passed in the intended package, target and features.

## Register a test that uses a scheduler

A scheduler must control the operations that determine the outcome. For example,
two writers propose revisions 1 and 2 for a record at revision 0. The production
function updates the revision only when the proposal is greater. Check the
returned decisions and the final revision together.

| First accepted proposal | Result for 1 | Result for 2 | Final revision |
|---|---|---|---|
| 1 | accepted | accepted | 2 |
| 2 | rejected | accepted | 2 |

Use Loom synchronization in the test build of this function. Inside
`loom::model`, create the record, spawn both writers with `loom::thread::spawn`,
join them and require the observed tuple to match one of these rows. Record
any thread, branch and preemption limits used for reproduction. A separate
control can use a load followed by an unconditional store in a test fixture.
Force both loads to see 0 and write 2 before 1. The control passes only when the
oracle detects that the final revision is 1. A timeout or an unrelated panic
does not demonstrate that the oracle works.

Here is an example for a package named `counter` with a test feature named
`model-locks` and a Cargo integration target at `tests/revisions.rs`. Replace
the example names with actual compiler and test identifiers in the package's
`formal/checks.json`. Put the harness dependency in the test configuration.

```json
{
  "schema": 1,
  "checks": [
    {
      "id": "revision-order",
      "phase": "locks",
      "owners": ["counter"],
      "package": "counter",
      "target": "revisions",
      "features": ["model-locks"],
      "tests": ["two_writers"],
      "controls": ["detect_out_of_order_store"]
    }
  ],
  "requirements": [
    {
      "owner": "counter",
      "phase": "locks",
      "rule": "Only a larger revision may replace the current value.",
      "checks": ["revision-order"]
    }
  ]
}
```

The crate containing `formal/checks.json` hosts its listed Cargo test targets
and declares its own requirements. List all packages whose rules a suite
covers in `owners`. Changes to the host or any owner select the suite. A
requirement may refer to a suite in another package when that suite names
the owner and has the same phase. Use `api/tests/integration/*/checks.json`
for cross-package registrations. Only `exploration` can declare `storage` or
`agreement` prerequisites. An empty `checks` list on a requirement leaves
that requirement open. An unknown ID is a registration error.

Keep the test names and control names disjoint in every suite. A positive
test and its control each need a separate passing execution record. A single
case with two branches cannot serve as both. To check the scheduler itself,
also use two scheduled threads with separate loads and stores and require
the harness to reach the faulty order within the recorded bounds.

Run `"$tool" plan --base "$base" --crate "$package" --json` from the repository
root. The named suite, target and cases must be selected. Then run
`"$tool" check --base "$base" --crate "$package" --json`. Confirm both tests
ran in the intended binary with the requested feature. As a registration
check, give the control a nonexistent test name in an isolated checkout.
The check must refuse the missing execution. Restore the name and rerun.

For a queue, use Shuttle tasks and synchronization with a seeded
`RandomScheduler` to control the writer and cancellation. Record the scheduler
seed, iteration limit and any failing schedule. Reproduce the
failure on the original build. Replay it after the fix if the scheduling points
still match. A change to synchronization can make a recorded task unrunnable.
In that case keep the original trace, report the incompatible replay, add a
regression for the same outcome and repeat the bounded campaign on the fixed
build. A scheduler error leaves the replay incomplete. Verify the delivered
value or cancellation result and the number of writes.

For reconnects, put the client and service on separate Turmoil hosts
using simulated TCP and time. Drop the reply after a commit, reconnect
and resend the same request ID. Check the returned result and one
recorded effect. Repeat the scenario through the real transport with
the same oracle. Record the fault timing relative to the commit along
with the simulation settings. Rerun registered scheduling cases with
`"$tool" check --base "$base" --crate "$package" --phase locks --json`.

For a stateful protocol, register a separate `exploration` case. If it uses a
store, set `"storage": true` and supply the `"agreement"` list of prerequisite
suite IDs. Each prerequisite uses phase `agreement` and runs the same cases
on both storage implementations. A stale write, a tied deadline and a restart
must leave the specified result and durable state. Replay the same action
sequence against the real implementation when checking a Stateright comparison.
Verify the transition preconditions and the post-state with Verus for
arbitrary allowed inputs. Report the finite search bounds separately.

A control is a passing test that detects a known wrong result. Include
the precise observation. For example, a retry with the same request ID
must leave one recorded effect after a lost reply. A control that applies
both messages produces two. With Shuttle, make a cancellation and a
send compete for one pending item. Exactly one can succeed, and a
cancelled item must have zero writes. Record the observed schedule and
the replay outcome. See [locks and awaits](locks.md).

## Existing protocol models

Use the `models` phase for registered TLA+ inputs. Inspect the source map,
actions, initial state, assumptions about outside writers, clocks and
fairness, and the finite configuration. TLC runs with `-seed 1` and `-fp 1`.
Read `workers`, `heap_mib` and `timeout_seconds` for each model in
the checkout’s `api/formal/models.json`. All three are required.

| Limit | `workers` | `heap_mib` | `timeout_seconds` |
|---|---|---|---|
| Minimum | 1 | 256 | 1 |
| Maximum | 4 | 6144 | 900 |

Two competing owners can test an invariant that at most one owner is active.
Check the ordinary case, then require the intended violation in the variant
with a relaxed exclusivity guard. Check the property verdict and
distinct-state count in the receipt. See [how to retain a trace](models.md#cases-and-controls).
A timeout, parse error or different failed invariant leaves the case incomplete.

Existing models cover protocol obligations. A model result cannot
qualify a new Rust implementation by itself. Before retiring a case,
review equivalent coverage of the receiver, external writers, store
agreement, deadlines and progress assumptions. See [model inputs](models.md).
