# Explore orders of real calls

Use exploration when several steps, workers, retries or expirations affect the
result. Run the actual Rust implementation. Use a controlled test store when
the result depends on store behavior.
Build all permitted actions from each state, apply them through the operation
entry points and compare whole resulting states. Use breadth-first order and
retain predecessors so a failing test can report the shortest sequence.

Include duplicate delivery, out-of-order replies, cancellation, crash and
restart, stale workers and deadline equality when they apply. At each step,
state the legal in-progress states and require the invariant. State the bounds
on data, workers, depth and time changes. Report whether the reachable queue
was exhausted or a configured bound was reached. State any fairness or
progress assumption and show the corresponding failure when the assumption
changes.

For exploration that depends on store behavior, run one agreement suite
against the in-memory store and a disposable MongoDB instance before using
exploration as implementation evidence. Compare full responses, persisted
fields and write effects from identical inputs. For a compare-and-set contract,
use matching, stale and concurrent claims and test the clock at comparison.
Declare the coverage of each shared check. Keep networked databases and
production data out of the local exploration process.

Register the real test fixture and its negative control. The control test must
pass by detecting the intended violation of the same rule. Include full-state
comparison when evaluating a faster search engine that uses fingerprints.
Stateright is a comparison option. It can use the same actions and transition
functions. Compare state counts and shortest paths with the full-state search.

## Register an applicable check

Use `formal/checks.json` beside the owning crate or `checks.json` in a shared
suite directory under `api/tests/integration/`. Version 1 uses the keys
`schema`, `checks` and `requirements`. A check has an `id`, `phase`, `owners`,
`package`, Cargo integration test `target`, and lists of `tests` and `controls`.
Optional `features` are Cargo features of that test package. Use integer
`schema` version 1, unique JSON keys, and distinct entries in every name
list. Use only these fields and the optional storage fields below. For a required
rule, list its `owner`, `phase`, `rule` and the `checks` that cover it. The
phase verifies that the rule owner appears in each referenced check's owners.
A test ID includes its package and integration target.

Set `storage` to `true` for an exploration that depends on store behavior.
Supply `agreement` as the prerequisite suite IDs. Each prerequisite must name
an `agreement` check. The tool runs those checks before the search, including
when diagnosing exploration on its own. A change to the package that hosts
an agreement check or owns its rule also selects the searches that rely on
it, even across packages with no Cargo dependency. Register the other
required agreement checks for each store owner. This includes requirements
of any additional owners reached through a shared agreement check. Changing
any of these checks selects the dependent search. An open store requirement
prevents the search from running. An open exploration requirement on a
selected search's owner also blocks exploration, even on a store-only edit.

The check has to find and execute every named positive case and control. A
control is a test that passes because it detected the intended bad result in
a deliberately changed fixture. It counts that result through nextest's
structured receipt for the exact integration test target. See the complete
[registration example](technologies.md#register-a-test-that-uses-a-scheduler).
