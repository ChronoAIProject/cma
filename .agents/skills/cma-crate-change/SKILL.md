---
name: cma-crate-change
description: Place, develop and verify any change under CMA's Rust workspace, including crate boundaries, proofs, tests and rule review.
---

# Change a CMA crate

Apply this procedure to every change under `api/`. It applies to maintainers,
contributors and agents. Start at the repository root in your own checkout.
Use the exact target revision as the comparison base. Keep tool output and
review evidence outside the tracked tree.

The examples use `base` for the target commit, `package` for the crate you
change, and `caller` for a crate that might use it. Set those values for your
change before running the commands.

## Prepare the checkout

Use a POSIX shell with Git, rustup, a C compiler (cc), curl, tar and unzip. The
launcher requires Python 3.11.4 or later. Setup can download CPython 3.14.11
when needed. The download requires mktemp and either sha256sum or shasum.
Setup supports Linux x86-64 and macOS arm64. It installs the pinned toolchains
and tools under `api/target/cma-crate-change/tools/` and verifies the checksums
of the release downloads recorded in [tool-pins.json](data/tool-pins.json).
Setup gets Rust through rustup and builds the tools designated for source
installation from locked crates.io sources. It installs Temurin Java and the
TLA+ tools JAR for the model phase.
Set `CMA_PYTHON` to select a specific Python 3.11.4 or later executable.
An unusable override refuses the launch. Unset it to enable host discovery.

```sh
# example: setup
.agents/skills/cma-crate-change/cma-crate-change setup
```

Continue once setup reports the pinned tools are ready. Use the same checkout
and lockfile for the checks. A missing tool or checksum mismatch needs a fix
before you can count any affected check as passed.

## Which tools apply

Set `tool=.agents/skills/cma-crate-change/cma-crate-change` at the repository root.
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

## 0. Place the code

Read **Does** and **Does not** before changing a crate. Read **Use it when** and
**Do not use it when** before calling or adding a dependency on one. Find an
exact charter line for the new responsibility and public path. Follow the
alternative for an unlisted caller. A line marked **a person judges** requires
maintainer review of the stated purpose.

```sh
# example: charter
.agents/skills/cma-crate-change/cma-crate-change charter --crate "$package"
.agents/skills/cma-crate-change/cma-crate-change who-may-use --crate "$package" --caller "$caller"
```

Keep one service's policy, vocabulary and storage in its own crates. Add a
caller-local wrapper or extension trait to specialize a shared mechanism. A
shared API needs a reason that fits the implementation and its callers.
Review normal, development, optional, build and target-specific dependencies.
New crates need a complete charter and an explicit place in the direction policy.

```sh
# example: plan
.agents/skills/cma-crate-change/cma-crate-change plan --base "$base" --json
```

Read the function actions, affected packages, required checks and review items.
Review both paths of a move. If ownership is missing or ambiguous, fix the
registration before relying on the selection. New, removed, moved or unowned
inputs and changes with uncertain ownership select the wider check.
Use [placement](references/placement.md) for examples of caller-local customization.

Declare cross-package inputs in the [product input map](data/product-inputs.json).
List repository-relative files or directories in `shared_paths` for reads
outside Cargo dependencies. Include directory traversals and reads made
through aliases, variables and helper functions. For example, when a test
walks another package's fixtures, register the fixture directory so that a
change to any file in it selects the test. Record build programs, their
source hashes, generated consumers and inputs in `build_programs`.

The planner also scans source literals and common path expressions. It cannot
infer arbitrary control flow or paths computed at run time. Register paths
assembled from constants, iterators, numeric fragments or formatting, and
those read by custom macros, scripts or documentation examples. Include
nested package directories reached through module lookup. Check the plan
with a change to just one shared input. Confirm that the expected packages
and images are selected. Repeat with an unrelated input to check isolation.

## 1. Classify functions

Inventory functions using the compiler. Use the full package, target and item
identity printed by the plan. Retain the trait and self type when a method
name is shared. Inspect items produced by macros, nested functions, private
functions and supported build configurations. Review the behavior of generated
traits at the boundary.

Every new function needs a rule or a reasoned data-only exemption. Every edited
function needs an explicit marker. An edited open or blocked function requires
a reason and review. Per crate, the unmarked count and the combined open and
blocked count cannot increase compared with the base. Every function in an
accepted crate needs a verified rule or a valid exemption.

Use an exemption for a projection, construction or representation that simply
carries data. Give arithmetic with a real bound, a choice of error, selecting
among candidates, validation and transitions their own rule. Serializing an
enum tag can be a total encoding even though it uses a `match`. A hash routine
that chooses which input fields participate or accepts a value based on the
hash still has an input or result rule. Record the reason and test the literal
contract for a data-only function.

```sh
# example: scaffold-function
.agents/skills/cma-crate-change/cma-crate-change scaffold function --crate "$package" --function "$function" --control "$control"
```

Check the listed files. Replace the stubs, wire the spec and independent
client into the crate, and complete the new case in the crate's boundary
test target. The tool preserves existing proof files and boundary cases.

For a new crate, scaffold its charter and source, fill all four sections, add
the crate to the workspace and register the permitted edges in the architecture
policy.

```sh
# example: scaffold-crate
.agents/skills/cma-crate-change/cma-crate-change scaffold crate --crate "$new_package"
```

## 2. Expose the decision to the verifier

Keep a pure implementation in one body. When I/O, time, an `await`, or an
opaque library type hides a decision, extract only the deciding part into a
pure function over inspectable inputs. The wrapper reads or converts inputs,
calls that function and carries out the result. Pin wrapper conversion errors
and observable effects through the public interface. Recheck source and
callers together after the split.

## 3. State, prove and challenge the rule

State what the result is for the full input domain, including exact refusal
order, boundaries and transitions. Put the contract at the production function
and definitions in its spec module. Use the same production body in Cargo and
Verus runs. Write an independent calling assertion in the crate and exercise
the client from outside the crate. Include literal facts about the last
accepted and first refused inputs.

Register a body edit and a definition edit for a production postcondition.
For a definition-only claim, register the definition edit. Keep each patch
small and require the rejection that names its obligation. The unmodified
body and clients must pass. A different failure, impossible precondition,
unchecked proof escape or fixture that never calls the function is a refusal.
See [proofs and clients](references/verus.md).

## 4. Test the public boundary

List public types, fields, functions, methods, trait implementations, constants,
aliases and re-exports. Drive tests from literal examples. Check the values and
precise errors outside the crate. Register the exact nextest case for each
proved rule. Compare the required cases with the executed, passing cases.

Run the comparison check to apply cargo-mutants to changed executable lines.
A survivor, timeout, resource stop or missing edit for a changed body needs
attention. Compile refusals and caught test failures have separate outcomes.
A missing return constructor or `Default` implementation can use a
[registered fixed value](references/mutation-values.md) for that exact body
candidate. The replacement must build and fail the named external assertion
with the complete baseline test set.
At whole-crate acceptance use every supported operator and an independent,
hand-written edit review of the cases mutation does not generate. Leave the
review incomplete if an independent reviewer has yet to test the contract.
See [boundary test classes](references/boundary-test-classes.md).

## 5. Verify order and synchronization

Register exploration when the rule spans operations. Drive the real Rust
functions through a bounded breadth-first search. State the bounds and record
the shortest sequence for a failure. For storage-backed exploration, run the
same agreement suite against the in-memory store and an isolated real MongoDB
instance. Register lock and await tests where ordering within a process is
material. Keep the expected winning state and effects explicit in real runs.
See [exploration](references/exploration.md) and [lock and await tests](references/locks.md).

If your change touches a registered TLA+ model or its covered code, verify the
source mapping and case bounds. Review the assumptions about clocks, storage
and callers, and replay a failing control through the real code where it
applies. See [models and source mapping](references/models.md).

## 6. Run the check

```sh
# example: check
.agents/skills/cma-crate-change/cma-crate-change check --base "$base" --json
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

```sh
# example: check-write
.agents/skills/cma-crate-change/cma-crate-change check --base "$base" --crate "$package" --write
```

For a full branch run, compare against the prior branch tip. For acceptance,
run the named crate's complete proof, test and mutation set with its review
inputs. Set `review_file` to the independent evidence JSON for the clean source
revision. See [proofs and clients](references/verus.md) for the required fields. Maintain the acceptance record with the reviewed crate contract.

```sh
# example: push
.agents/skills/cma-crate-change/cma-crate-change check --push --base "$base"
```

```sh
# example: acceptance
.agents/skills/cma-crate-change/cma-crate-change check --accept --crate "$package" --review-input "$review_file"
```

A check returns 0 when the requested checks pass, 1 for a refusal, and 3 when
the checks pass and a review declaration is due. Use the named phase and stable
refusal code to find the input and fix it. A missing or unexecuted selected
check leaves qualification incomplete. Run `explain` without a code to generate
the complete refusal table.

```sh
# example: explain
.agents/skills/cma-crate-change/cma-crate-change explain INV-UNMARKED
```

## 7. Declare changes for review

Put the tested revision, base, selected checks and review items in the pull
request. Include old and new rule text, statuses, changed client assertions and
lost or renamed boundary tests. Ask a maintainer for `proof-rule-change` when a
proof obligation or acceptance changes. Ask for `boundary-change` when a
charter, local edge, crate or shared public interface changes. Keep contract API
changes additive. For a failing check, keep the code and outcome visible and fix
the check before asking for a passing review.

When changing this skill, run `self-test` through its entry command. The fixture
verifies the examples and exercises expected refusals as well as passing paths.
