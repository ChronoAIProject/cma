# Test locks, waits and cancellation

Identify the operations sharing each mutex, atomic, fence, queue, or wait.
Record the guard lifetime across any `await`, the caller's cancellation point
and all externally visible effects after cancellation or restart. State which
orderings are allowed and the precise postcondition. Use one implementation
with test-provided synchronization where a scheduling harness requires it.

- Loom can explore allowed interleavings of in-process locks and atomics.
  Route the relevant operations through its types. Assert the possible results
  and final state, and challenge the ordering with a small control.
- Shuttle can sample larger async interactions, such as cancellation racing a
  queued write. Record the seed, iteration limit and failing schedule. Reproduce
  it on the original build. If the repaired code changes scheduling points,
  record any incompatible replay and rerun the scenario and bounded campaign.
  Compare with a real execution. Make a panic-based control match the specific
  invariant message with `#[should_panic(expected = "...")]`. An unrelated
  scheduler panic or an exhausted schedule does not satisfy the control.
- Turmoil can simulate host-level transport, lost replies and reconnects.
  Register the hosts, timing bounds and restart assumptions. Include the real
  transport and receiver in a separate boundary test.

Register the applicable target for the OpenChrono `locks` phase. Match the harness
configuration to the target. Ordinary test execution outside the harness
misses harness-only scheduling paths. A timeout or unfinished required schedule
leaves the check open. Keep scheduling claims scoped to the explored bound and
exercise real cancellation and recovery at the product boundary too.

See [the scheduler registration example](technologies.md#register-a-test-that-uses-a-scheduler).
