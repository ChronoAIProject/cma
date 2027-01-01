# Prove a real Rust function with Verus

Use OpenChrono's proof phase. Setup pins the Verus release by SHA-256 and
supplies its Rust compiler and solver. Keep the deciding body
shared by the product build and verifier. Give Verus only the supported input
shape. Use checked contracts throughout. Record assumptions about outside
operations and check them with independent boundary tests.

1. Name the observable behavior and its exact input domain. For a predicate
   returning true or false, state both directions. For a selection or error,
   state what wins, including ties and priority. For amounts, state overflow,
   rounding and the last allowed input explicitly.
2. Put the product contract on the production function. Use a named predicate
   when it improves clarity and define it from the rule. A separate client
   calls the function, uses its guarantee, and asserts an independently stated
   result. Place another check with access to private code if the contract is
   private. Give the client exact literal boundary facts that hold without the
   call's guarantee.
3. Give each production postcondition a body control and a definition
   control. A definition-only claim requires a definition control. Change only
   that obligation in each patch. A body edit must fail the named postcondition.
   A definition edit must fail the named independent client assertion. Recheck
   the original with both clients and the same toolchain.
4. Register the exact integration case that observes the contract through the
   public boundary, with complete returned values or errors. Require that case
   to run. Count a proof only after the verifier has verified that production
   obligation in this run.

A new statement and compatible changes to the implementation still need an
independent rule review. A claim that its own implementation is correct by
definition cannot establish intent. A missing predicate, an unrelated error or
resource exhaustion leaves the proof incomplete.

The contributor command compares the compiler inventory and rule declarations
with the supplied base. Mark existing open or blocked cases with a specific
reason. Closed acceptance requires all deciding functions to be proved and
all exemptions to match the data they carry.

Quick and regular proof runs challenge the audit on a direct proof in each
target that has one. The controls remove the contract, switch the executable
body by configuration and omit an inventory row. A fourth control runs
Verus on a temporary copy of the target without the selected contract.
The whole target must verify with exactly that function absent from the
successful executable checks. The audit must reject that incomplete result.
A failed verifier run or a different set of omissions fails the control.

## Register a rule and its controls

Add a `verus_spec` attribute to a proved function. A regular source comment on
an unproved function uses one of these forms. Use the em dash and separate
fields with ` | `. Short forms rely on matching links in `formal/obligations.tsv`.
A row can supply registration data for the function. The source marker remains
required for new and edited functions and for acceptance.

```text
// formal: no decision — Carry the input unchanged.
// formal: blocked — Keep the exact refusal order. | checks::refuses_bad_input
// formal: open — Reject an expired request. | request_is_live
// formal: core — Convert the API limit and return the checked result. | limits::accepts
```

State the registered postcondition as a direct call to a named predicate
or an equality between the result and a named specification call. Check
that the predicate constrains the actual result on every required path.

The inventory checks the outer form of the first postcondition and reads
the first static call in the postconditions as the predicate. A top-level
implication or disjunction in that first position triggers `PROOF-CLAIM`.
You can use conditions inside a predicate and in `requires`. Keep the
words `true` and `false` out of the entire `verus_spec` attribute,
including `requires`. Put comments above the attribute on their own
lines. The inventory rejects `//` and `/*` on any line of the attribute.

For example, if a second callback runs only when the first returns true,
define a named precondition in the specification module. Include the first
callback's input requirements and the exact condition under which the
second must accept its input. Express the Boolean result there and call
that precondition from `requires`. Preserve all original conditions and
check that real callers satisfy them. A proof of the return value alone
does not establish the number or order of callback invocations.

The obligations header is `function`, `kind`, `status`, `decision`, `reason`,
`category`, `link`, separated by tabs. A proved entry uses status `statement`.
The generator writes `proved` only after an executed Verus result. Open entries
use `stated, proof open`, blocked entries use `cannot be stated in this tool`,
and an entry linked to a proved core uses `proved by core`. Keep rows and source
markers consistent. The rule concerns caller-visible behavior. The reason
explains the exemption, open obligation or boundary of the proof.

Link a wrapper to the function whose proof it uses. The inventory requires
a chain of explicit calls to free functions or inherent methods in the
same compiled target. The inventory matches source calls to typed compiler
records and checks the identities of the called functions. An incomplete
record cannot establish a link. Calls inside generated async bodies or
closures, trait dispatch, function pointers and library callbacks require
other evidence. Do not claim a verified delegation on those grounds.
A static path alone cannot show that a call runs. Review which branches
actually call it, the arguments they supply and how they use the result.
Exercise those paths through the public API. When a delegation changes,
the comparison replays the controls of the linked proof, including those
of a previous core that is still present.

An external inherent method can appear under `Other calls` with its resolved
owner from MIR when the call and callee spans identify one typed call.
When a macro repeats the same span pair, the call counts in THIR and MIR
must agree and every MIR target at those spans must be identical. Otherwise
the comparison keeps the original typed target and flags the unresolved
owner for review. An unresolved owner on either side triggers the linked
proof controls even if the implementation number is unchanged. A typed call
within a Cargo target can establish a proof link. A binary can also use the
library of the same Cargo package when its typed call resolves to the exact
Cargo library artifact and the compiler item index and complete path match.
The proof remains owned by the library target, and the binary receives only
the delegation link.

Put the assertion on its own line in `formal/client/client.rs` or an included
client module. Use the predicate, optional control key, proof client and exact
Cargo integration test name in the registration.

```text
assert(result == (input <= 32)); // checks accepts_limit as limit with check_limit in accepts_last_value
```

Use `formal/negative/limit-body.patch` and
`formal/negative/limit-definition.patch` for the two edits. If a named nested
closure or separate spec needs its own control, append `closure of` or
`definition of` and the compiler identity of its owner to the client comment.
Open claims also need `formal/open/limit.patch` and an executable example in
`formal/client/open.rs` that distinguishes the original and changed bodies.

For whole-crate acceptance, supply `--review-input` pointing to the independent
review file for the clean source commit. Save it as UTF-8 JSON with unique
keys in every object and finite numbers. Use the keys `schema` (1), `crate`,
`revision`, `reviewer` and `hand_edits`. Each hand edit names its `description`,
the exact nextest case `test` and the `outcome` `caught`. For example,
`"test": "checks::limit_tie"` names that case in the boundary integration
target for the selected crate. A case from another target, a skipped case or
a case that did not pass in this run cannot support acceptance. Include the
compiler `function` identity for each function unrepresented in the mutation
run. When naming a function, use a boundary case registered for that function
in coverage or a client assertion. For an unproved data projection, place the
exact case name in the obligation's `link` field. Use a distinct description
for each change to a function. A single edit can fail several cases and still
counts once. The checker validates these links and the passing baseline.
The reported hand-edit total counts validated review rows. The independent
reviewer must compare the rows with the saved patches, apply each distinct
edit, observe the named assertion failure and pass the restored run. Keep the
patches, review file and execution logs outside source control.

The reviewed entry in the checkout’s `api/formal/accepted.tsv` records the
Cargo package name, its locked nextest boundary command, the proved-decision count and the
sorted, comma-separated legacy model IDs covering that crate. Use `-` when
no model covers it. Keep the acceptance entry with the corresponding proof,
test and charter changes.

An architect-confirmed library boundary can retain its `formal: blocked`
marker in an accepted crate. Record it in
`api/formal/accepted-library-boundaries.tsv` using the following ordered tab-separated columns, `crate`, `function`, `file`, `fingerprint`, `reason`, and `review`.
Use the exact compiler function identity and repository-relative source path.
The fingerprint is the lowercase SHA-256 of the UTF-8 compiler inventory
fingerprint used by `proof_pipeline.marked`. Copy the exact marker reason and
cite the architect's recorded disposition in `review`. Include one row per
function. Remove or renew a record when the reviewed source or reason changes.
An exception remains in the unproved inventory and participates in all three
ratchet counts. It satisfies only the accepted crate's blocked-row gate.
Keep the same registered boundary test and independent evidence.

A separate named delegation review can close the review request produced by
an exact one-crate self-comparison when the same compiler route appears on
both sides. Commit `api/formal/reviewed-delegations.tsv` with the ordered TSV
columns `crate`, `function`, `file`, `source`, `product`, `delegation`, and
`review`. Cite the original reviewed source commit and the architect's
review. For a crate-bound review, generate `product` with
`delegation_receipts.crate_fingerprint(checkout, commit, crate, packages)`.
`packages` is the workspace member map from `checkout.metadata()`. A
`crate-v1:` fingerprint covers the caller crate, its local dependencies, the
relevant locked package graph, and the workspace Cargo and toolchain inputs.
An unprefixed `product_fingerprint` still covers the whole product tree.

Generate `delegation` using `delegation_fingerprint` on each review item
emitted by that exact self-comparison. The compiler compares routes afresh.
A crate-bound receipt accepts only the named, tracked caller and an identical
route on the same product inputs. New callers and changed routes request
ordinary review even when another receipt is valid. Dirty product checkouts
and cross-tree comparisons retain all review requests. The inventory and
boundary results report matching records in `reviewed_delegations`. Proofs,
controls and native tests still run with their existing checks.

The verifier runs whole bodies and links clients through library targets.
A binary's deciding code needs a library target for verified external clients
and open-code witnesses. Cargo still inventories binary targets.

## Import a verified library

When a proof uses a contract from another workspace library, add an entry
to the caller's `formal/imports.json`.

```json
{
  "schema": 1,
  "imports": [
    {
      "caller": "reader",
      "caller_kind": "lib",
      "alias": "sensor",
      "package": "sensor-model",
      "version": "0.1.0",
      "library": "sensor_model",
      "crate_types": ["rlib"],
      "features": ["calibrated"]
    }
  ]
}
```

Use the caller's Rust crate name and target kind, the Rust dependency alias,
and the producer package and library names reported by Cargo. Match the
complete crate types and active features of the library unit Cargo builds
for this caller, including `default` when Cargo activates it. The locked
dependency must be a normal workspace library on the caller's target
platform. Each caller target can declare an alias once.

The proof runner checks the producer body, both client forms, negative
controls and coverage before importing its export. Rust compiler checks
continue to use the original Cargo library.
