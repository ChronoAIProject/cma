import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const directory = fileURLToPath(
  new URL("../../api/crates/layer1-public/tests/fixtures/public-contract-operations/", import.meta.url),
);
const methods = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE"];
const pathSegment = /^(?:[A-Za-z0-9._~%!$&'()+,;=:@-]|\{[A-Za-z0-9_.-]+\})*$/;
const classifications = ["openapi", "legacy_gateway", "supplemental_auth", "supplemental_asset"];
const text = (value) => typeof value === "string";
const stringList = (value) => Array.isArray(value) && value.every(text);
const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const stringMap = (value) => object(value) && Object.values(value).every(text);
const status = (value) => /^\+?\d+$/.test(value) && Number(value) <= 65535;
const nullable = (check) => (value) => value === null || check(value);

function fields(value, required, optional = {}) {
  if (!object(value)) return "expected object";
  for (const [key, check] of Object.entries(required)) {
    if (!Object.hasOwn(value, key) || !check(value[key])) return `invalid or missing ${key}`;
  }
  for (const key of Object.keys(value)) {
    if (Object.hasOwn(required, key)) continue;
    if (!Object.hasOwn(optional, key)) return `unknown field ${key}`;
    if (!optional[key](value[key])) return `invalid ${key}`;
  }
}

function documentation(value) {
  return fields(value, { section: text, cells: text }) === undefined;
}

function isolation(value) {
  return fields(value, { positive: text, negative: text, proof: text }) === undefined;
}

export function parseOperation(raw) {
  const entry = JSON.parse(raw);
  const key = `${entry?.method} ${entry?.path}`;
  const error = fields(
    entry,
    {
      version: Number.isInteger,
      method: text,
      path: text,
      classification: (value) => classifications.includes(value),
      source: text,
      required_problems: stringList,
    },
    {
      required_response_headers: (value) =>
        object(value) && Object.entries(value).every(([code, headers]) => status(code) && stringMap(headers)),
      required_protocol_failures: stringList,
      opaque_protocol_failures: nullable(text),
      unsupported_success: nullable(text),
      non_problem_statuses: (value) =>
        stringMap(value) && Object.keys(value).every(status),
      unreachable_problems: stringMap,
      unreachable_protocol_failures: stringMap,
      documentation: nullable(documentation),
      isolation: nullable(isolation),
    },
  );
  if (error) throw new Error(`${key}: ${error}`);
  if (entry.version !== 1) throw new Error(`${key}: unsupported version`);
  if (
    !methods.includes(entry.method) ||
    !entry.path.startsWith("/") ||
    entry.path.includes("//") ||
    !entry.path.split("/").every((segment) => pathSegment.test(segment) && !/[\r\n]/.test(segment))
  ) {
    throw new Error(`${key}: invalid method or path`);
  }
  const doc = entry.documentation;
  if (["openapi", "legacy_gateway"].includes(entry.classification) && !doc) {
    throw new Error(`${key}: missing documentation`);
  }
  if (
    doc &&
    (!/^[a-z0-9-]+$/.test(doc.section) || /[\r\n]/.test(doc.section) ||
      /[\r\n]/.test(doc.cells) || !doc.cells.endsWith("|") || !doc.cells.replace(/[|\s]/g, ""))
  ) {
    throw new Error(`${key}: invalid documentation row`);
  }
  return entry;
}

export function operationFilename(method, path) {
  const encoded = path.replace(/[^a-z0-9_-]/g, (char) =>
    char === "/" ? "~" : `%${char.charCodeAt(0).toString(16).padStart(2, "0")}`,
  );
  return `${method.toLowerCase()}${encoded}.json`;
}

export function loadContractOperations(folder = directory) {
  const records = new Map();
  for (const name of readdirSync(folder).sort()) {
    if (name === "README.md") continue;
    try {
      if (!name.endsWith(".json")) throw new Error("expected an operation JSON file");
      const entry = parseOperation(readFileSync(join(folder, name), "utf8"));
      const key = `${entry.method} ${entry.path}`;
      if (records.has(key)) throw new Error(`duplicate operation ${key}`);
      const expected = operationFilename(entry.method, entry.path);
      if (name !== expected) throw new Error(`operation ${key} requires ${expected}`);
      records.set(key, entry);
    } catch (error) {
      throw new Error(`${join(folder, name)}: ${error.message}`, { cause: error });
    }
  }
  if (records.size === 0) throw new Error(`${folder}: no operation files`);
  return records;
}
