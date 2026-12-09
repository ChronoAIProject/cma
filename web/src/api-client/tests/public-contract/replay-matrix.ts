import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import { ApiError, ProtocolError, createClient } from '../../index.js';
import { record } from '../../schema.js';
import { context, type ContractCase, type Dispatch } from './context.js';
import { deliveryExchange } from './deliverables.js';
import { expectation, expectedRequestUrl, problemBody } from './expectations.js';
import { isReceiptRead } from './metrics.js';
import { browserOperations } from './navigation.js';

const inventoryFile = new URL(
  '../../../../../api/crates/layer1-public/tests/fixtures/public-contract-inventory.json',
  import.meta.url,
);

export { inventoryFile };

const refusalOnly = new Set([
  'GET /api/v1/agents/{id}/terminal',
  'DELETE /api/v1/responses/{response_id}',
  'POST /api/v1/responses/{response_id}/cancel',
]);

function namedProblem(fixture: ContractCase): boolean {
  const { body, bodyKind, status } = fixture.response;
  return (
    status >= 400 &&
    bodyKind === 'json' &&
    body !== null &&
    typeof problemBody(fixture)?.code === 'string' &&
    !(fixture.operation === 'GET /auth/session' && status === 401) &&
    !(
      isReceiptRead(fixture) &&
      status === 501 &&
      problemBody(fixture).code === 'usage_receipts_disabled'
    )
  );
}

export function registerReplayMatrix(
  corpus: readonly ContractCase[],
  dispatch: Readonly<Partial<Record<string, Dispatch>>>,
  restOnlyOperations: ReadonlySet<string>,
) {
  const wire = new Map<string, ContractCase[]>();
  for (const fixture of corpus) {
    if (
      restOnlyOperations.has(fixture.operation) ||
      dispatch[fixture.operation] === undefined ||
      expectation(fixture) !== 'wire'
    )
      continue;
    const cases = wire.get(fixture.operation) ?? [];
    cases.push(fixture);
    wire.set(fixture.operation, cases);
  }

  it('has a typed replay for each inventoried SDK operation', () => {
    const inventory = record(JSON.parse(readFileSync(inventoryFile, 'utf8')));
    const operations = Object.keys(record(inventory.operations));
    expect(operations.sort()).toEqual(
      [...wire.keys(), ...browserOperations, ...restOnlyOperations].sort(),
    );
    const withoutSuccess = [...wire]
      .filter(([, fixtures]) => !fixtures.some((fixture) => fixture.response.status < 400))
      .map(([operation]) => operation);
    expect(withoutSuccess.sort()).toEqual([...refusalOnly].sort());
  });

  for (const [operation, fixtures] of wire) {
    const invoke = dispatch[operation];
    if (invoke === undefined) throw new Error(`Missing typed dispatch for ${operation}`);
    const example = fixtures.find((fixture) => fixture.response.status < 400) ?? fixtures[0];
    if (example === undefined) throw new Error(`Missing request fixture for ${operation}`);
    // Use a recorded request, including its command key and any prerequisite reads.
    // Only the response is replaced, so malformed requests cannot satisfy this check.
    const replay = (reply: Response) => {
      const exchange = deliveryExchange(
        { ...example, response: { ...example.response, status: reply.status } },
        [...corpus],
      );
      let nextRequest = 0;
      const fetch = vi.fn<typeof globalThis.fetch>(async (url, init) => {
        const current = exchange[nextRequest++];
        if (current === undefined) throw new Error('Unexpected replay request');
        const actual = new URL(String(url));
        const expected = expectedRequestUrl(current);
        expect(actual.pathname).toBe(expected.pathname);
        expect([...actual.searchParams].sort()).toEqual([...expected.searchParams].sort());
        expect(init?.method ?? 'GET').toBe(current.request.method);
        return current === exchange.at(-1)
          ? reply
          : Response.json(current.response.body, { headers: current.response.headers });
      });
      const client = createClient({
        baseUrl: 'https://contract.example',
        cookies: true,
        fetch,
      });
      return {
        result: Promise.resolve().then(() => invoke(context(client, example))),
        attempted: () => expect(fetch).toHaveBeenCalledTimes(exchange.length),
      };
    };

    it(`wire protocol failure: ${operation}`, async () => {
      const { result, attempted } = replay(
        Response.json(
          { status: 400, code: 'invalid_request', title: 'Request failed' },
          { status: 422, headers: { 'content-type': 'application/problem+json' } },
        ),
      );
      await expect(result).rejects.toBeInstanceOf(ProtocolError);
      attempted();
    });

    if (!fixtures.some(namedProblem)) {
      it(`named gateway problem: ${operation}`, async () => {
        const { result, attempted } = replay(
          Response.json(
            { status: 503, code: 'service_unavailable', title: 'Service unavailable' },
            {
              status: 503,
              headers: { 'content-type': 'application/problem+json', 'retry-after': '2' },
            },
          ),
        );
        const error: unknown = await result.catch((cause: unknown) => cause);
        expect(error).toBeInstanceOf(ApiError);
        expect(error).toMatchObject({
          status: 503,
          code: 'service_unavailable',
          retryAfterMs: 2000,
        });
        attempted();
      });
    }
  }
}
