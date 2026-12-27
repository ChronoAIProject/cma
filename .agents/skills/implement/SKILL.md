---
name: implement
description: Implement or refactor a change under api/ in the CMA Rust workspace. Choose the owning crate, plan the change, update proof inputs and tests, then automatically run verify before reporting completion.
---

# Implement a Rust workspace change

Use the checkout that contains the code. Run commands from its repository
root even when a plugin host loads these instructions from a cache.
Use the same procedure for every crate. Keep each crate’s responsibilities,
function markers, proof inputs and tests with the crate. Keep package names,
function-specific rules and exceptions out of the shared scripts.

Set `base` to the actual target commit, `package` to the Cargo package name
and `caller` to the intended caller. First follow
[setup](../verify/SKILL.md#prepare-the-checkout). Consult the
[verification tool guide](../verify/references/technologies.md) to match
each behavior to its checks. Reuse the existing registrations for that
behavior. The plan and the final check use the same target commit.

## 0. Place the code

Read **Does** and **Does not** before changing a crate. Read **Use it when** and
**Do not use it when** before calling or adding a dependency on one. Find an
exact charter line for the new responsibility and public path. Follow the
alternative for an unlisted caller. A line marked **a person judges** requires
maintainer review of the stated purpose.

```sh
# example: charter
.agents/skills/verify/verify charter --crate "$package"
.agents/skills/verify/verify who-may-use --crate "$package" --caller "$caller"
```

Keep one service's policy, vocabulary and storage in its own crates. Add a
caller-local wrapper or extension trait to specialize a shared mechanism. A
shared API needs a reason that fits the implementation and its callers.
Review normal, development, optional, build and target-specific dependencies.
New crates need a complete charter and an explicit place in the direction policy.

```sh
# example: plan
.agents/skills/verify/verify plan --base "$base" --json
```

Read the function actions, affected packages, required checks and review items.
Review both paths of a move. If ownership is missing or ambiguous, fix the
registration before relying on the selection. New, removed, moved or unowned
inputs and changes with uncertain ownership select the wider check.
Use [placement](../verify/references/placement.md) for examples of caller-local customization.

Declare cross-package inputs in the checkout’s `api/formal/product-inputs.json`.
List repository-relative files or directories in `shared_paths` for reads
outside Cargo dependencies. Include directory traversals and reads made
through aliases, variables and helper functions. For example, when a test
walks another package's fixtures, register the fixture directory so that a
change to any file in it selects the test. Record build programs, their
source hashes, generated consumers and inputs in `build_programs`. Use a
list even for one shared path, test program caller or image root. Use
workspace package names and repository-relative paths. Include the build
program itself in its `code` map with its SHA-256 digest.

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
among candidates, validation and transitions their own rule. A tag projection
can use a `match` when the compiler identifies every unit variant of the input
enum, each variant has one unguarded arm, and each arm returns a distinct
string or nonnegative integer literal. The match must only read the input and
return its tag. A hash routine that selects input fields or accepts a value
based on the hash still has an input or result rule. Record the reason and
test the literal contract for a data-only function.

The inventory uses the pinned Rust compiler’s HIR and THIR to identify
branches, comparisons, explicit calls and compiler-inserted calls. It also
uses MIR to check for destruction in callers of receiver getters. A method
name alone cannot establish a data projection. A decision here or in a
directly resolved helper conflicts with a data-only marker (`INV-DECISION`).
Missing call evidence fails verification (`INV-CALL`). You can still run
the [single-crate boundary diagnostic](../verify/SKILL.md#run-the-check)
to test the registered cases. Expose the projection or prove the delegated
rule and its wiring. Keep existing proofs and boundary tests.

```sh
# example: scaffold-function
.agents/skills/verify/verify scaffold function --crate "$package" --function "$function" --control "$control"
```

Check the listed files. Replace the stubs, wire the spec and independent
client into the crate, and complete the new case in the crate's boundary
test target. The tool preserves existing proof files and boundary cases.

For a new crate, scaffold its charter and source, fill all four sections, add
the crate to the workspace and register the permitted edges in the architecture
policy.

```sh
# example: scaffold-crate
.agents/skills/verify/verify scaffold crate --crate "$new_package"
```

## 2. Expose the decision to the verifier

Keep a pure implementation in one body. When I/O, time, an `await`, or an
opaque library type hides a decision, extract only the deciding part into a
pure function over inspectable inputs. The wrapper reads or converts inputs,
calls that function and carries out the result. Pin wrapper conversion errors
and observable effects through the public interface. Recheck source and
callers together after the split. A change to an existing wrapper marked
`proved by core` requires review of the arguments, result and side effects.
Use the old and new source in `RULE-UNPROVED` to choose boundary cases that
distinguish the two behaviors. Include changes to macro invocations.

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
See [proofs and clients](../verify/references/verus.md).

## 4. Test the public boundary

List public types, fields, functions, methods, trait implementations, constants,
aliases and re-exports. Drive tests from literal examples. Check the values and
precise errors outside the crate. Register the exact nextest case for each
proved rule. Compare the required cases with the executed, passing cases.

Run the comparison check to apply cargo-mutants to changed executable lines.
A survivor, timeout, resource stop or missing edit for a changed body needs
attention. Compile refusals and caught test failures have separate outcomes.
A missing return constructor or `Default` implementation can use a
[registered fixed value](../verify/references/mutation-values.md) for that exact body
candidate. The replacement must build and fail the named external assertion
with the complete baseline test set.
At whole-crate acceptance use every supported operator and an independent,
hand-written edit review of the cases mutation does not generate. Leave the
review incomplete if an independent reviewer has yet to test the contract.
See [boundary test classes](../verify/references/boundary-test-classes.md).

An unpublished Cargo package under `api/tests/integration` with the integration
charter can contain only enabled test targets and dev dependencies. The compiler
inventory, proof and mutation steps apply to the changed product crates. The
product check lists and runs every test in each affected integration target,
including tests marked ignored. Each test must pass. Benchmarks are outside
this check. Retain each previously listed test in its target and keep previously
enabled tests enabled.

Set `CMA_INTEGRATION_TEST_RUNNER` to the absolute path of a trusted fixture
launcher outside the checkout. Install the bundled standalone
[integration-runner](../verify/integration-runner) outside the candidate checkout, or
supply an equivalent supervisor. The skill passes the pinned Cargo command, its
arguments and explicit launcher inputs to that runner and validates nextest's
structured output. The launcher creates disposable services, a private home and
temporary state, and supplies only fixture credentials and endpoints. It runs
the supplied command unchanged in the isolated environment, forwards its output
and exit status, and cleans up the fixture. A successful test run needs a
passing result for every listed test, including ignored tests. See
[integration runner](../verify/references/integration-runner.md) for installation,
prerequisites, explicit inputs and limits.

## 5. Verify order and synchronization

Register exploration when the rule spans operations. Drive the real Rust
functions through a bounded breadth-first search. State the bounds and record
the shortest sequence for a failure. For storage-backed exploration, run the
same agreement suite against the in-memory store and an isolated real MongoDB
instance. Register lock and await tests where ordering within a process is
material. Keep the expected winning state and effects explicit in real runs.
See [exploration](../verify/references/exploration.md) and [lock and await tests](../verify/references/locks.md).

If your change touches a registered TLA+ model or its covered code, verify the
source mapping and case bounds. Review the assumptions about clocks, storage
and callers, and replay a failing control through the real code where it
applies. See [models and source mapping](../verify/references/models.md).

## 6. Invoke verify automatically

Once the edits and their tests are ready, follow the
[verify workflow](../verify/SKILL.md) in this turn. Run the following
command without waiting for another request. It invokes the same local CI
check as standalone verify and returns its complete output and exit code.
Run it once per edit cycle. Use the checkout command even if the host does
not support nested skill calls.

```sh
# example: implement
.agents/skills/implement/implement --base "$base" --json
```

If a workspace check stops a refactor, [compare the findings with the
target](../verify/SKILL.md#compare-findings-during-a-refactor). Continue the
split and the affected crates’ checks while you track existing findings.
Fix any new or worsened finding in this change.

Fix failures in their owning code or input and repeat verification. A
diagnostic phase alone cannot qualify a change. Preserve the review items
on exit 3 and follow [reporting](../verify/SKILL.md#report-the-result-for-review).
State the tested revision, outstanding findings and any unexecuted checks.
