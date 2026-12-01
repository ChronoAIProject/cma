import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { loadContractOperations } from "./public-contract-operations.mjs";

const methods = [
  "get",
  "post",
  "put",
  "patch",
  "delete",
  "head",
  "options",
  "trace",
];

export function missingOperations(document, markdown) {
  if (!document || !document.paths || Array.isArray(document.paths)) {
    throw new Error(
      "The input must be an OpenAPI document with a paths object.",
    );
  }
  const inventory = markdown.match(
    /<!-- openapi-operations:start -->([\s\S]*?)<!-- openapi-operations:end -->/,
  )?.[1];
  if (inventory === undefined)
    throw new Error("The documentation has no operation inventory.");
  const documented = new Set(
    [
      ...inventory.matchAll(
        /\| `(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS|TRACE) ([^`\s]+)` \|/g,
      ),
    ].map((match) => `${match[1]} ${match[2]}`),
  );
  const base = document.servers?.[0]?.url ?? "";
  const prefix = base.startsWith("/") ? base.replace(/\/$/, "") : "";
  const operations = Object.entries(document.paths).flatMap(([path, item]) => {
    if (
      !path.startsWith("/") ||
      !item ||
      typeof item !== "object" ||
      Array.isArray(item)
    ) {
      throw new Error("The OpenAPI paths must contain path-item objects.");
    }
    return methods
      .filter((method) => item[method])
      .map((method) => `${method.toUpperCase()} ${prefix}${path}`);
  });
  if (operations.length === 0)
    throw new Error("The OpenAPI document has no operations.");
  return operations.filter((operation) => !documented.has(operation));
}

export function renderOperationInventory(template, operations) {
  const rows = new Map();
  for (const [key, { documentation }] of [...operations].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) {
    if (!documentation) continue;
    const { section, cells } = documentation;
    if (!rows.has(section)) rows.set(section, []);
    rows.get(section).push(`| \`${key}\` |${cells}`);
  }
  const sections = new Set();
  const rendered = template.replace(/^<!-- contract-operations:([a-z0-9-]+) -->$/gm, (_, section) => {
    if (sections.has(section)) throw new Error(`Duplicate documentation section ${section}`);
    sections.add(section);
    return (rows.get(section) ?? []).join("\n");
  });
  for (const section of rows.keys()) {
    if (!sections.has(section)) throw new Error(`Missing documentation section ${section}`);
  }
  return rendered;
}

function agentManagerMarkdown() {
  const template = readFileSync(
    new URL("../../api/crates/layer1-public/tests/fixtures/openapi-operation-inventory.md", import.meta.url),
    "utf8",
  );
  return renderOperationInventory(template, loadContractOperations());
}

function main(args) {
  if (args.length === 1 && args[0] === "--render") {
    process.stdout.write(agentManagerMarkdown());
    return;
  }
  if (args.length !== 0 && args.length !== 2) {
    throw new Error("usage: check-api-docs.mjs [--render | openapi.json documentation.md]");
  }
  const document = JSON.parse(readFileSync(args[0] ?? 0, "utf8"));
  const markdown = args.length === 2 ? readFileSync(args[1], "utf8") : agentManagerMarkdown();
  const missing = missingOperations(document, markdown);
  if (missing.length > 0) throw new Error(`Missing documented operations:\n${missing.join("\n")}`);
  console.log(
    `API documentation covers all operations across ${Object.keys(document.paths).length} OpenAPI paths.`,
  );
}


if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(
      error instanceof Error
        ? error.message
        : "API documentation check failed.",
    );
    process.exitCode = 1;
  }
}
