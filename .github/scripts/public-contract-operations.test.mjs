import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  loadContractOperations,
  operationFilename,
  parseOperation,
} from "./public-contract-operations.mjs";

const cases = JSON.parse(readFileSync(new URL(
  "../../api/crates/layer1-public/tests/fixtures/contract-operation-loader-cases.json",
  import.meta.url,
), "utf8"));

test("matches the shared loader examples", () => {
  const entry = parseOperation(JSON.stringify(cases.operation));
  assert.deepEqual(entry, cases.operation);
  assert.equal(operationFilename(entry.method, entry.path), cases.filename);
  for (const { set, message } of cases.invalid) {
    const raw = JSON.stringify({ ...entry, ...set });
    assert.throws(() => parseOperation(raw), (error) => !message || error.message.includes(message));
  }
});

test("rejects missing and duplicate operation files", () => {
  const directory = mkdtempSync(join(tmpdir(), "cma-operation-test-"));
  try {
    assert.throws(() => loadContractOperations(directory), /no operation files/);
    const raw = JSON.stringify(cases.operation);
    writeFileSync(join(directory, cases.filename), raw);
    assert.deepEqual([...loadContractOperations(directory).keys()], ["GET /api/v1/Sample/{item_id}.json"]);
    writeFileSync(join(directory, "z-duplicate.json"), raw);
    assert.throws(
      () => loadContractOperations(directory),
      /z-duplicate.json: duplicate operation GET \/api\/v1\/Sample\/\{item_id\}\.json/,
    );
  } finally {
    rmSync(directory, { recursive: true });
  }
});
