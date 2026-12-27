# Fixed values for noncompiling function-body mutations

The mutation phase first runs the pinned cargo-mutants campaign on its normal
selection. A generated function-body replacement can fail to compile because
its return type lacks `Default` or the constructor cargo-mutants guessed. An
author can register a fixed value of the real return type for that specific
candidate. A missing or unusable value leaves the build refusal in place.

Put the version 1 input in `api/crates/NAME/formal/mutation-values.json`, beside
the proof controls. Read the exact candidate expression from the tool's list.
Use the compiler inventory function identity, the workspace-relative Rust path
and the SHA-256 of the inventory's UTF-8 function text with trailing newlines
removed. The digest binds the function text without making preceding line shifts
invalidate it. Use an exact nextest integration case that passes on the original
body and asserts behavior that the fixed value changes.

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

Rust type-checks the resulting expression in the original function. A control
preserves a generated `Some` or `Ok` branch and supplies its payload. A missing
constructor has no defined value. Choose a fixed value whose effect on its
caller can be reviewed. Give each selected candidate its own observable fault.
The tool checks for repeated rendered values in a function. Review aliases and
other Rust expressions that can construct the same value with different text.

The runner requires one inventoried function, an exact original whole-body diff
and a structured rustc diagnostic at the generated expression. It recognizes
missing `Default` and missing `new`, `from` and `from_iter` for the supported
generated expressions. It refuses other diagnostics. Registration adds at most
32 single-body replays. Each build and test inherits the campaign watchdog and
deadline. A compiled replacement must fail an assertion in the named
integration test. The reported location must match an `assert!`, `assert_eq!`,
or `assert_ne!` invocation or its debug form in the unchanged test source.
Use a direct standard-library assertion in the registered test. Prefer an
absolute path such as `::std::assert_eq!`, with `std` resolving to the Rust
standard library. The runner checks the source location and failure text.
It can spot some same-file macro declarations and does not resolve imports
or macro expansions.

For comparisons that need context, use
`::std::assert_eq!(actual, expected, "context for this comparison")`. The
standard equality failure still starts with the expected diagnostic. A custom
message on `::std::assert!` replaces the default `assertion failed:` prefix
and can lead to `MUT-RUNNER` even when the registered test fails. Use
`::std::assert!(condition)` for a boolean witness and put the context in the
test name or a nearby comment. If you keep a separate, more detailed test,
register the exact nextest case ID of the direct witness and rerun the
campaign.
Nextest's stdout must report the same complete test set as the original baseline.
The restored copy must pass that set again before the campaign can pass.

Raw evidence goes under `api/target/cma-crate-change/mutation-evidence/` for a
registered campaign. Set `CMA_MUTATION_EVIDENCE_DIR` to keep it elsewhere outside
the copied inputs. Each run has its own directory with the original list,
comparison diff, outcomes, generated diffs and raw logs. The replacement
receipt links to those originals and records its own diff, build, test and
assertion location. The summary reports generated catches and typed catches
independently. A generated build refusal remains visible even when the
corresponding typed replacement is caught.

Review the correspondence between the generated body change, supplied value
and failing assertion as part of the boundary test change. The independent
hand-edit review still covers edits outside cargo-mutants' operator set.
