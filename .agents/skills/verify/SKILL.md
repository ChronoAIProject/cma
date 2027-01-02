---
name: verify
description: Verify changes in the CMA Rust workspace, run local CI, diagnose a failed check or review proof and boundary evidence. Use directly or as the final step of implement.
---

# Verify a Rust workspace change

Run the checks against the current checkout. Use the repository paths below
even when OpenChrono was installed in a plugin cache. This workflow can start
independently. It never invokes implement or edits product code. Only request
`--write` when refreshing generated evidence.

Use this skill for changes under `api/`. Start at the repository root in your own checkout.
Use the exact target revision as the comparison base. Keep tool output and
review evidence outside the tracked tree.

Use this procedure and the same local check for every package. Put each
package's responsibilities, markers, proof inputs and tests beside its code.
Keep workspace policy and cross-package registrations in their data files.
When a check needs a correction, test it with unrelated names and inputs.
Keep package names, function-specific cases and exceptions out of the driver.

The examples use `base` for the target commit, `package` for the crate you
change, and `caller` for a crate that might use it. Set those values for your
change before running the commands.

## Prepare the checkout

Use a POSIX shell with Git, rustup, a C compiler (cc), curl, tar and unzip. The
launcher requires Python 3.11.4 or later. Setup can download CPython 3.14.11
when needed. The download requires mktemp and either sha256sum or shasum.
Setup supports Linux x86-64 and macOS arm64. It installs the pinned toolchains
and tools under `api/target/openchrono/tools/` and verifies the checksums
of the release downloads recorded in [tool-pins.json](data/tool-pins.json).
Setup gets Rust through rustup and builds the tools designated for source
installation from locked crates.io sources. It installs Temurin Java and the
TLA+ tools JAR for the model phase.
Set `CMA_PYTHON` to select a specific Python 3.11.4 or later executable.
An unusable override refuses the launch. Unset it to enable host discovery.

```sh
# example: setup
.agents/skills/verify/verify setup
```

Continue once setup reports the pinned tools are ready. Use the same checkout
and lockfile for the checks. A missing tool or checksum mismatch needs a fix
before you can count any affected check as passed.

## Which tools apply

Set `tool=.agents/skills/verify/verify` at the repository root.
The shell launcher starts the Python driver, which uses Git and Cargo metadata
to select changed packages and their consumers before any phase runs. Run
`plan` to see what applies. Read the rows for the behavior you change and run
the full `check` before review. To investigate one phase, set `phase` to its
name below and use `"$tool" check --base "$base" --phase "$phase" --json`.
Run the full check again after a fix. See
[commands, versions and examples](references/technologies.md)
for setup, evidence and limits.

| What you change | Check phase | Tools and evidence |
|---|---|---|
| Responsibility, dependency or public API | `boundaries` | Use cma-ci, rust-analyzer and compiler probes for direction and consumers, `cargo tree` for service default features, and Clippy for configured disallowed paths. Compare exports with rustdoc JSON, cargo-public-api and cargo-semver-checks. Run cargo-deny separately for dependency policy. |
| Function or method | `inventory` | Check rustc and rustdoc identities against the markers, including private and macro-generated code. For crates using `verus_keep_ghost`, extract Verus's intermediate representation with `--no-verify --log vir`. |
| Decision or contract | `proofs` | Use Verus with Z3 on the production body and clients. Require the intended postcondition failure for a body control and the named client assertion failure for a definition control. |
| Public behavior | `boundary-tests` | Use cargo-nextest to run external callers. Match the package, test binary and passing case IDs to the registered rules. |
| Behavior observable by a caller | `mutation` | Use cargo-mutants with cargo-nextest 0.9.151 on changed executable lines and on the whole crate at acceptance. An independent reviewer tests edits the operators miss. |
| Persistent effects | `agreement` | Use cargo-nextest to run the registered cases against the in-memory store and isolated MongoDB. Compare results, readback and transaction boundaries before exploring orders. |
| Retries or sequences of operations | `exploration` | Use cargo-nextest to run the registered bounded breadth-first search over real Rust functions with full-state equality. Use Stateright as an optional cross-check. Record bounds and the shortest failing sequence. |
| Shared state, cancellation or communication between hosts | `locks` | Use cargo-nextest to run registered targets. Use Loom for small lock and atomic protocols, Shuttle for sampled async schedules and Turmoil for delays, lost replies and reconnects. Keep failing schedules for replay and pair network scenarios with real transport tests. |
| Modeled protocol | `models` | Run the registered TLA+ cases with TLC and Java. Check their bounds, controls and mapping to Rust. |
| Rule, exemption or acceptance claim | `review` | Inspect changed contracts and unresolved decisions. Match independent hand edits to the actual failures and restored passing tests. |
| Code, dependencies or build inputs | `product` | Use rustup, rustfmt, rustc, Clippy, cargo-nextest and rustdoc for locked builds, lints, tests and doctests. |

See [verification by behavior](references/technologies.md#verification-by-behavior)
for examples using Loom, Shuttle, Turmoil and Stateright. A library choice or
an example run alone establishes neither a checked-in suite nor a product
test run. Register each applicable Cargo test target with its tests and
controls. Count the suite when the full check's JSON receipt shows every
registered case passed in the selected package, target and features.

## Select the checks

Read the plan against the target commit before running local CI. The
[development workflow](../implement/SKILL.md) explains how to place the change
and prepare proof inputs. For a verification-only request, report missing
inputs and failed phases directly. Keep the full check and diagnostic runs
separate.

## Run the check

```sh
# example: check
.agents/skills/verify/verify check --base "$base" --json
```

Use the actual target commit, including changes in the working tree and any
new source files. `--crate` adds a package to the affected set. Workspace
qualification checks boundary direction for every package.
`--write` refreshes generated coverage after successful verification. To refresh
coverage in a diagnostic run, use `--phase proofs`. Review the coverage diff with
the code, tests and proof inputs.

To diagnose one package, add `--only-crate "$package"` to `plan` or to `check`
with `--phase inventory`, `proofs`, `boundary-tests` or `review`. For example,
`check --base "$base" --only-crate "$package" --phase inventory --json`
compares compiler inventories and obligations for that package. This mode
accepts a Git tree object as the base, allows read-only checks and reports the
phase as a crate diagnostic. Run the workspace check against a comparison
commit for qualification.

With `--only-crate` and `--phase boundary-tests`, a missing proof of a
callee’s behavior still returns `INV-CALL` and exit 1. If the compiler
records and test inputs are complete, the tool also runs the registered
boundary target. An increase in explicitly open functions, unmarked functions
or their combined count with blocked functions remains a failure even when
the cases pass. Each unmarked function that becomes blocked is listed for
review. Inspect `evidence.crates` on the failed phase for the cases that passed.
A missing receipt leaves the run unconfirmed. Resolve
each refusal and rerun the complete check before qualification.

For an exact source baseline, run `verify baseline --base "$source" --crate "$package" --json`
with the product checkout at `$source`. The command reports inventory refusals
alongside available Verus results and registered controls. Unusable proof
inputs are reported separately. A baseline refusal keeps the command red
even when proofs or controls succeed. Baseline results cannot supply
qualification receipts or update coverage.

For `formal: core`, a call in the compiler-generated outer body of an async
function can reach a proved local rule. An async callee supplies a path through
its own body when the typed call is the direct operand of the compiler's await
conversion. Unpolled futures, nested closures and nested async blocks do not
supply that link. A binary can reach a proved function of its own Cargo package
when rustc resolves the call to the exact package library unit and item.

```sh
# example: check-write
.agents/skills/verify/verify check --base "$base" --crate "$package" --write
```

For a full branch run, compare against the prior branch tip. For acceptance,
run the named crate's complete proof, test and mutation set with its review
inputs. Set `review_file` to the independent evidence JSON for the clean source
revision. See [proofs and clients](references/verus.md) for the required fields. Maintain the acceptance record with the reviewed crate contract.

```sh
# example: push
.agents/skills/verify/verify check --push --base "$base"
```

```sh
# example: acceptance
.agents/skills/verify/verify check --accept --crate "$package" --review-input "$review_file"
```

A check returns 0 when the requested checks pass, 1 for a refusal, and 3 when
the checks pass and a review declaration is due. Use the named phase and stable
refusal code to find the input and fix it. A missing or unexecuted selected
check leaves qualification incomplete. Run `explain` without a code to generate
the complete refusal table.

```sh
# example: explain
.agents/skills/verify/verify explain INV-UNMARKED
```

## Compare findings during a refactor

A dependency direction or naming violation fails the comparison. The checker
continues independent phases and keeps the failed result. A missing report,
tool failure or stopped mutation run can still halt the comparison. The
checker leaves coverage unchanged after a boundary refusal. Inspect each phase, including any prerequisite that
prevented a check from running. A failed boundary phase may also leave
public API or caller checks unfinished.

Reproduce the failing phase on the target commit in a
separate checkout with the same checker, policy, tool versions and options.
Keep the target source and dependency graph intact. If you cannot make a
comparable run, leave the finding unresolved.

Match each finding to its rule and the underlying dependency, source or
call site on both revisions. Check changed inputs and moved code, including
repeated findings. Counts alone cannot show whether a problem is new.
Record what remains, what the change resolves and what it adds or worsens.

Continue with the affected packages’ individual phases above and run the
relevant tests. Track each existing finding with the crate responsible for
resolving it. Keep review requests and the failed workspace result visible.
Rerun the full check after the fixes. Only a complete run can qualify the
change.

## Report the result for review

Put the tested revision, base, selected checks and review items in the pull
request. Include old and new rule text, statuses, changed client assertions and
lost or renamed boundary tests. Ask a maintainer for `proof-rule-change` when a
proof obligation or acceptance changes. Ask for `boundary-change` when a
charter, local edge, crate or shared public interface changes. Keep contract API
changes additive. For a failing check, keep the code and outcome visible and fix
the check before asking for a passing review.

When changing either skill, run `.agents/skills/verify/verify self-test`.
Run as an unprivileged user so the file permission checks can execute.
Every discovered unit test must run and pass. An empty suite, a skip or an
expected failure stops the check. The fixture then runs the documented examples
and checks both successful commands and expected refusals.
