# Rules for public boundary tests

List the public types, fields, variants, aliases, trait implementations and methods before writing tests.
Drive each family from a literal table. Keep expectations independent of the code under test.
For each rule, apply the edit to a second member, run the integration target alone, then restore the file.
Record the failing test or the compiler error in the test target. A broken library build proves nothing about a test.

| What to assert for every applicable member | One-line edit to try |
| --- | --- |
| For each record and tagged variant, decode a valid object, then remove each required field or tag alone and expect an error. | Put `#[serde(default)]` on a required string. |
| For each optional field, omit it alone and compare the default, an explicit null where allowed, and the resulting output. | Give a missing cursor a nonempty default. |
| For each skipped field, check its value after decoding and its absence on output even when populated. | Change `skip` to `skip_serializing`. |
| For each key, tag and label, try plausible old names, wrong case and padding, keeping all other members valid. | Add `#[serde(alias = "size")]` to a limit. |
| For each tagged form, check its own extra-field policy, including unit cases. | Add `deny_unknown_fields` to an extensible form. |
| For every pair of switches, check all four combinations on input, output and validation. Include explicit false and vary any required companion field. | Gate one switch on the other. |
| For every transparent string wrapper, including generated IDs, decode a raw string with Serde's `StrDeserializer`. | Remove `#[serde(transparent)]` from the generated wrapper. |
| For every fieldless enum with numeric input, decode each original index and reject the first invalid index. | Swap two declarations without changing wire names. |
| For each hashed unit variant, compare its hash with the hash of its original discriminant using the declared integer type and the same hasher. | Change only the last discriminant to a larger number. |
| For every ordered enum, compare equality, cmp and partial_cmp for all pairs against table positions. | Reverse two late variants. |
| For each ordered ID, compare all pairs with their inner strings including A, a and padded values. | Compare lowercased strings. |
| For every record and variant payload, create two equal values independently, then vary one field at a time, including two different present values. Compare distinct variants too. | Leave the last field out of PartialEq. |
| For each generated identity, compare a clone and a fresh object with identical inputs. | Ignore the generated identity in equality. |
| For every Clone implementation, invoke Clone through a generic helper, including Copy types. Check each variant and every field. | Return the first variant from Clone. |
| For each advertised marker, require its bound in a generic call. | Remove Eq or Copy from the derive list. |
| For every const function, use its result in a const expression and compare the value. | Drop const from the signature. |
| For every function re-export, pass both function items to `same<T>(_: T, _: T)`. Name the path test on module rows. | Replace the re-export with a forwarding function. |
| For each error, use a nonempty payload and compare the complete message, code and source where present. | Delete a payload interpolation. |
| For every Debug case, compare the whole variant or record, field order, nesting and values. Format time components from fixture times. | Delegate Debug to Display. |
| For each Display wrapper, check width, alignment and precision in addition to plain output. | Forward the formatter to the inner string. |
| For each emitted diagnostic, assert the level, target, message, fields and count. | Override the target on one event. |
| For every opaque constructor, projection or key input, compare padded mixed-case text against the unpadded form. | Trim the projected ID. |
| For every stored key, submit padded and differently cased forms separately without a later overwrite. Check spaces in values. | Lowercase the key on lookup. |
| For each strict time parser, try otherwise valid dates with padding and changed separators or case. | Trim before parsing. |
| For every retained byte sequence, use distinct bytes throughout and compare all getters. | Reverse the fingerprint before storing it. |
| For every retained time or duration, use subsecond precision and check the exact value. | Rebuild the duration from whole seconds. |
| For each page constructor and map, check non-palindromic input order, visit order, output, cursor and metadata. | Reverse the iterator before mapping. |
| For each derived cutoff, vary policy length beyond the first two values and include invalid unrelated filters. | Validate the full request before computing the cutoff. |
| For each permission set, grant two permissions in reverse order and leave a third out. Check iteration and each permission through every public check. | Allow all requests when the set has multiple entries. |
| For every recipient rule, put the matching subject or organization last and supply a nonempty list of unrelated organizations. | Accept any nonempty membership list. |
| For each list validator, put an invalid entry after a valid one and test whitespace separately from empty text. | Validate only the first element. |
| For every early success, check malformed input and mismatched scope first. Assert the precise refusal. | Return success for a view before checking the owner. |
| For every evidence search, put a qualifying grant third. Vary revocation independently on the requester and supporting evidence. | Stop searching after two entries. |
| For each resource, give usage, limit and ratio different numbers. Raise peaks independently and check open, close and abandon. | Return occupancy in the usage field. |
| For every optional reading, omit each component alone between qualifying samples. Assert both silence and retained progress. | Substitute zero for a missing limit. |
| For each state machine, use different entry and exit counts and a nondefault delay. Test just before, at and across cancellation. | Use the entry count to begin settling. |
| For every path that reports elapsed time, including normal close and teardown, check truncation and the first wrapped duration. | Clamp to the field maximum before narrowing. |

Include constants, external re-exports and module aliases. Keep the owning
crate responsible for behavior behind an external re-export. Test duplicate
fields, aliases and defaults at each nested level. For an ignored misspelling,
assert the literal default and contrast it with a nondefault value from the
correct spelling. For a singleton, apply the control to the sole member.
Name the reason when no member matches a class.
