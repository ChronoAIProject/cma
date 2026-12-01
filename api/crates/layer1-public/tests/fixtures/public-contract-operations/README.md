# Public contract operations

Add one JSON file for each exact HTTP method and path template in the Agent
Manager contract. Start with a nearby operation and set version `1`, the
uppercase method, the exported path, the classification, and the source
reference. Use `openapi` for operations exported in the Agent Manager spec.

The filename starts with the lowercase method. In the path, replace each slash
with `~`, keep lowercase ASCII letters, digits, hyphens and underscores, and
encode every other byte as `%hh` using lowercase hex. For example, use
`get~api~v1~agents~%7bid%7d.json` for `GET /api/v1/agents/{id}`.
The loader finds new files automatically.

- Add a documentation section and the Markdown cells after the operation
  column for each OpenAPI operation. Reuse a section in
  `../openapi-operation-inventory.md`. Run
  `node .github/scripts/check-api-docs.mjs --render` from the repository root
  to view the table.
- Add a success case and a case for every required named HTTP problem or
  protocol failure under `../public-contract/`. Keep cases that share state
  together. Give each case a unique ID and update its Web replay dispatch
  when needed. Cite the source and reason for explicit exceptions.
- For routes covered by tenant isolation, add the positive and negative
  case IDs and proof kind to the operation file. Use the existing isolation
  checks to verify scope and run the referenced cases.
