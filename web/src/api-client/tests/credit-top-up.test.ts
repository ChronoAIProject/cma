import { describe, expect, it } from 'vitest';
import { errorFromBody } from '../http-problem.js';
import { creditTopUpLink } from '../sandbox-funding.js';

const billing = 'https://identity.example/billing';
const checkout = billing + '?tab=billing&action=topup';

describe('credit refusal recovery', () => {
  it('preserves the bare billing address in a Responses refusal and opens checkout', () => {
    const problem = errorFromBody(
      new Response(null, { status: 402 }),
      {
        error: {
          type: 'invalid_request_error',
          code: 'insufficient_credits',
          message: 'Add credits before starting new work.',
          param: null,
          recovery_actions: ['top_up'],
          top_up_url: billing,
        },
      },
    );
    expect(problem).toMatchObject({
      status: 402,
      extensions: { recovery_actions: ['top_up'], top_up_url: billing },
    });
    expect(creditTopUpLink(billing, billing)).toBe(checkout);
  });

  it.each([
    'https://elsewhere.example/billing',
    'https://identity.example/other',
    'https://identity.example/billing?tab=billing&action=topup',
    'https://identity.example/billing#credits',
    'https://name:password@identity.example/billing',
    'http://identity.example/billing',
  ])('rejects an address outside the bare configured page %s', (value) => {
    expect(creditTopUpLink(value, billing)).toBeUndefined();
  });

  it('requires the deployment-owned page and HTTPS', () => {
    expect(creditTopUpLink(billing, undefined)).toBeUndefined();
    const insecure = 'http://identity.example/billing';
    expect(creditTopUpLink(insecure, insecure)).toBeUndefined();
  });
});
