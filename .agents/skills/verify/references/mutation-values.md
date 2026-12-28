# Fixed values for noncompiling function-body mutations

The mutation phase first runs the pinned cargo-mutants campaign on its normal
selection. A generated function-body replacement can fail to compile because
its return type lacks `Default` or the constructor cargo-mutants guessed. An
author can register a fixed value of the real return type for that specific
candidate. A missing or unusable value leaves the build refusal in place.

Put the version 1 input in `formal/mutation-values.json` under the directory
containing the package's `Cargo.toml`, beside the proof controls. Read the exact
candidate expression from the tool's list.
Use the compiler inventory function identity, the workspace-relative Rust path
and the SHA-256 of the inventory's UTF-8 function text with trailing newlines
removed. The digest binds the function text without making preceding line shifts
invalidate it. Use an exact nextest integration case that passes on the original
body and asserts behavior that the fixed value changes. For nested packages,
the Rust path includes every directory from the Cargo workspace root, and the
nextest case uses the package name declared in its manifest.

```json
{
  "version": 1,
  "replacements": [
    {
      "function": "bounds",
      "file": "crates/sample/src/lib.rs",
      "function_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "generated": "Default::default()",
      "value": { "ok": { "tuple": [{ "none": true }, { "none": true }] } },
      "test": "sample::boundary$bounds_preserve_given_limits",
      "reason": "Return successful bounds with both limits absent."
    }
  ]
}
```

Values may be booleans, signed or unsigned integer literals in the 64-bit
range, borrowed string literals, or a single tagged value.

| Tag | JSON value |
| --- | --- |
| `none` | `true` |
| `some`, `ok`, `err` | One nested value |
| `tuple`, `array` | An array of up to 16 values |
| `string` | A string for a standard-library owned String |
| `variant` | A qualified unit-variant path, such as `Phase::Waiting` |
| `record` | A type or variant path and a field object, such as `{"path":"Phase::Quiet","fields":{"count":0}}` |
| `parameter` | A zero-based input position in the compiler signature, such as `{"parameter":0}` |

A return type with borrowed or generic fields may have no closed value.
For that case fix which input to return or include in the constructed value.
The runner matches the pinned rustdoc signature to a plain parameter binding
in rustc's representation of the same function body. Constant patterns,
destructuring and ambiguous names cannot supply a value.
The registration cannot specify an argument name, call or Rust expression.
A method receiver occupies position zero when present. Keep the generated
tuple arity when the generated expression is a tuple of defaults.

A parameter projection fixes the source of a value. The payload can vary
between calls. Review the recorded positions and the assertion separately
from the generated edit. A build failure alone never supplies a catch.

Rust type-checks the resulting expression in the original function. A control
preserves a generated `Some` or `Ok` branch and supplies its payload. A missing
constructor has no defined value. Choose a fixed value whose effect on its
caller can be reviewed. Give each selected candidate its own observable fault.
The tool checks for repeated rendered values in a function. Review aliases and
other Rust expressions that can construct the same value with different text.

The runner requires one inventoried function, an exact original whole-body diff
and a structured rustc diagnostic at the generated expression. It recognizes
missing `Default` and missing `new`, `from` and `from_iter` for the supported
generated expressions. For a return type like `Reply<()>` defined by
`type Reply<T> = Result<T, E>;`
with a named error type, the tool may also generate `Reply::new(())`,
`Reply::from(())` and `Reply::from_iter([()])`. Register each reported
expression separately. These unit arguments require the exact diagnostic
for a missing Result constructor or a mismatched unit argument, including
the compiler locations for that call. Other type errors remain refusals.
The runner first rebuilds each registered generated edit in the isolated copy.
It compares each complete compiler error with the original report, including
the target, package identity, messages, child notes, suggestions, source spans
and UTF-8 byte offsets. A missing, repeated or different error stops the replay
before the replacement value is tested.

Registration adds at most 32 single-body replays. Each build and test inherits the campaign watchdog and
deadline. A compiled replacement must fail an assertion in the named
integration test. The reported location must match an `assert!`, `assert_eq!`,
or `assert_ne!` invocation or its debug form in the unchanged test source.
Put the decisive standard-library assertion directly in the registered case.
An absolute path such as `::std::assert_eq!` makes the intended macro clear.
The runner checks the failure location and the panic stack from the normal
build. It then uses the pinned workspace Clippy driver to obtain rustc's
assertion expansion spans. The macro definitions must come from the pinned
Rust standard library, and the outer invocation must match the failure in the
unchanged integration test. Imported or local macros that produce a similar
panic do not supply that evidence. Nextest must reproduce the assertion failure
with the executable from the Clippy build. The same test set must pass after
restoration with both build configurations. Clippy sets `cfg(clippy)` in the
additional build. The runner refuses that condition in the registered
integration target when rustc reports it. Keep the witness available in both
configurations.

For comparisons that need context, use
`::std::assert_eq!(actual, expected, "context for this comparison")`. For a
boolean witness use `::std::assert!(condition)` with its default diagnostic.
Put context in the test name or a nearby comment. A custom boolean message
uses the same panic entry point as a plain formatted panic. Use the equality
form when the message belongs in the credited failure. If a helper or a
custom panic hook prevents the runner from observing the assertion in the
registered case, move the decisive assertion to that case and rerun the
campaign.

Nextest's stdout must report the same complete test set as the original baseline.
The restored copy must pass that set again before the campaign can pass.

Raw evidence goes under `api/target/openchrono/mutation-evidence/` for a
registered campaign. Set `CMA_MUTATION_EVIDENCE_DIR` to keep it elsewhere outside
the copied inputs. Each run has its own directory with the original list,
comparison diff, outcomes, generated diffs and raw logs. The replacement
receipt links to those originals and records its own diff, both builds and
test runs, executable hashes, assertion location and compiler provenance. The summary reports generated catches and typed catches
independently. A generated build refusal remains visible even when the
corresponding typed replacement is caught.

Review the correspondence between the generated body change, supplied value
and failing assertion as part of the boundary test change. The independent
hand-edit review still covers edits outside cargo-mutants' operator set.
