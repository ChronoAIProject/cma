// @vitest-environment node
import { readFileSync } from 'node:fs';
import { expect, it, vi } from 'vitest';
import {
  Cma,
  errorFromResponse,
  ProtocolError,
  SandboxFundingError,
  ValidationError,
} from '../index';

const root = 'https://cma.example';
const path = '/api/v1/account/sandbox-standing';
const fixture = (name: string) =>
  readFileSync(
    new URL('./sandbox-standing-golden/c4-standing-' + name + '.json', import.meta.url),
    'utf8',
  );

function clientFor(body: string) {
  const fetch = vi.fn<typeof globalThis.fetch>(
    async () => new Response(body, { headers: { 'content-type': 'application/json' } }),
  );
  return { sdk: new Cma({ baseUrl: root, fetch }), fetch };
}

it('reads the explicit disabled variant without caching or sending a payer selector', async () => {
  const { sdk, fetch } = clientFor('{"enabled":false}');
  await expect(sdk.sandboxStanding.read()).resolves.toEqual({ enabled: false });
  expect(fetch).toHaveBeenCalledOnce();
  const [url, options] = fetch.mock.calls[0]!;
  expect(String(url)).toBe(root + path);
  expect(options).toMatchObject({ method: 'GET', cache: 'no-store', redirect: 'error' });
  expect(options?.body).toBeUndefined();
});

it.each(['normal', 'grace', 'buffer_exceeded', 'service_limit', 'account_suspended'])(
  'validates the published %s decision without changing the authority fields',
  async (name) => {
    const body = fixture(name);
    const { sdk, fetch } = clientFor('{"enabled":true,"standing":' + body + '}');
    await expect(
      sdk.sandboxStanding.read({ minStandingRevision: '9007199254740993' }),
    ).resolves.toEqual({ enabled: true, standing: JSON.parse(body) });
    expect(String(fetch.mock.calls[0]?.[0])).toBe(
      root + path + '?min_standing_revision=9007199254740993',
    );
  },
);

it.each(['01', '-1', '9223372036854775808', '1.0', '1\n'])(
  'rejects a noncanonical revision before dispatch: %j',
  (minStandingRevision) => {
    const { sdk, fetch } = clientFor('{"enabled":false}');
    expect(() => sdk.sandboxStanding.read({ minStandingRevision })).toThrow(ValidationError);
    expect(fetch).not.toHaveBeenCalled();
  },
);

it.each([
  '{"enabled":false,"standing":null}',
  '{"enabled":true}',
  '{"enabled":0}',
  '{"enabled":true,"\u005cenabled":false}',
  '{"enabled":true,"enabled":false}',
  '{"enabled":true,"standing":' +
    fixture('normal').replace(
      '"service_id":"cma-sandbox"',
      '"service_id":"cma-sandbox","\\u0073ervice_id":"cma-sandbox"',
    ) +
    '}',
  '{"enabled":true,"standing":' +
    fixture('grace').replace('"within_negative_buffer"', '"ok"') +
    '}',
  '{"enabled":true,"standing":' + fixture('normal').replace('"continue_compute",', '') + '}',
  '{"enabled":true,"standing":' + fixture('normal').replace('"continue_compute"', '"top_up"') + '}',
  '{"enabled":true,"standing":' + fixture('normal').replace('"42"', '"0042"') + '}',
  '{"enabled":true,"standing":' +
    fixture('normal').replace('"1796880120000"', '"1796880120001"') +
    '}',
  '{"enabled":true,"standing":' +
    fixture('normal').replace(
      '"https://identity.example/billing',
      '"http://identity.example/billing',
    ) +
    '}',
])('rejects invalid closed standing data (%#)', async (body) => {
  const { sdk } = clientFor(body);
  await expect(sdk.sandboxStanding.read()).rejects.toBeInstanceOf(ProtocolError);
});

const restricted = {
  type: 'invalid_request_error',
  code: 'sandbox_funding_restricted',
  message: 'Spending is restricted.',
  param: null,
  reason_code: 'service_limit',
  retryable: false,
  account_ref: 'acct-fixture',
  standing_revision: '42',
  top_up_url: 'https://identity.example/top-up',
};

function problem(status: number, body: unknown, headers?: HeadersInit) {
  return errorFromResponse(new Response(JSON.stringify({ error: body }), { status, headers }));
}

it('retains the complete authority on a terminal C5 refusal', async () => {
  const error = await problem(402, restricted);
  expect(error).toBeInstanceOf(SandboxFundingError);
  expect(error).toMatchObject({ status: 402, isRetryable: false, funding: restricted });
  expect(await problem(402, { ...restricted, standing_revision: null })).toBeInstanceOf(
    ProtocolError,
  );
  expect(await problem(402, restricted, { 'x-cma-response-id': 'accepted' })).toBeInstanceOf(
    ProtocolError,
  );
  expect(await problem(402, { ...restricted, retryable: true })).toBeInstanceOf(ProtocolError);
});

it('keeps outage and no-current-authority distinct from a terminal refusal', async () => {
  const unavailable = {
    ...restricted,
    type: 'server_error',
    code: 'sandbox_funding_unavailable',
    reason_code: 'funding_unavailable',
    retryable: true,
    standing_revision: null,
    account_ref: null,
    top_up_url: null,
  };
  const error = await problem(503, unavailable, { 'Retry-After': '5' });
  expect(error).toBeInstanceOf(SandboxFundingError);
  expect(error).toMatchObject({
    status: 503,
    isRetryable: true,
    retryAfterMs: 5000,
    funding: unavailable,
  });
  expect(await problem(503, unavailable)).toBeInstanceOf(ProtocolError);
  expect(
    await problem(503, { ...unavailable, account_ref: 'acct-fixture' }, { 'Retry-After': '5' }),
  ).toBeInstanceOf(ProtocolError);
});
