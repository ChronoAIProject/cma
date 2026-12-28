# Place code using the crate charter

Read `Does` and `Does not` for the crate you plan to edit. Choose the line that
owns the behavior. Read `Use it when` and `Do not use it when` for each crate
you plan to call. Check both the list of permitted callers and the stated
purpose. New crates need all four sections, a side, a layer and a role.

The workspace lists service names, allowed layers and the minimum vocabulary
for shared crates in `[workspace.metadata.cma.charter]` in `api/Cargo.toml`.
Include every required term in a shared crate's `forbidden` list. Use
lowercase ASCII letters and digits, with single underscores between words.
When introducing the workspace table, preserve the services and layers in
the base charters and the terms common to all shared charters. Keep the
workspace entries when extending them. Review additions alongside the crate
charters.

A shared library offers common contracts or mechanisms. Code specific to a
service stays with that service. For example, given a shared `RetryAfter` type, keep a
service's choice about delivery in a local wrapper. A local extension trait
can express the caller's budget. A caller can also pass a duration to the
shared constructor while keeping its defaults in the caller.

```rust
use shared_contract::RetryAfter;
use std::time::Duration;

struct DeliveryWait(RetryAfter);

impl DeliveryWait {
    fn within_budget(&self, seconds: u64) -> bool {
        self.0.seconds() <= seconds
    }
}

trait RetryBudget {
    fn fits(&self, limit: u64) -> bool;
}

impl RetryBudget for RetryAfter {
    fn fits(&self, limit: u64) -> bool {
        self.seconds() <= limit
    }
}

fn service_wait(delay: Duration) -> RetryAfter {
    RetryAfter::after(delay)
}
```

Inspect service names in identifiers, feature declarations, cfg attributes
and string values, including code that is disabled on your host. Shared
libraries must leave service-specific route choices, defaults and collection
names with the caller. The check reads Rust string, byte-string and C-string
tokens and simple string-only calls to `concat!`. Inspect generated values
and computed expressions separately. Keep public wire values unchanged
when moving their ownership. Exercise both producers and consumers in a
contract test. An intentional shared value still needs a placement review.

Assign every public path, including variants and re-exports, to a single
`Does` line. Prefer private helpers and checked constructors. Give each
`Do not use it when` rule an alternative. Put shared storage contracts beside
their data owner, and keep access to each service's own collections.

The check reports the forbidden edge or caller, production references that
point to one service, forbidden vocabulary or resolved Rust paths, and the
old and new public surface. Move one-sided behavior to the indicated owner.
Review edge or charter changes with the target crate's caller rules. Restore
any incompatible change to an additive contract.
