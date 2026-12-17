import { expect } from 'vitest';
import { ApiError, ValidationError, errorFromResponse, type Cma } from '../../index.js';
import type { ContractCase } from './context.js';

export const browserOperations = new Set([
  'GET /auth/login',
  'POST /auth/logout',
  'GET /auth/callback',
  'GET /api/v1/triggers/public/{public_id}/button/{placement_id}',
  'POST /api/v1/triggers/public/{public_id}/open/{placement_id}',
  'GET /api/v1/triggers/public/{public_id}/open/{placement_id}',
  'GET /api/v1/agents/{id}/desktop/ws',
]);

/** Navigation URLs are SDK output; browser redirects and callback handling remain composition-only. */
export async function verifyNavigation(
  client: Cma,
  fixture: ContractCase,
  response: Response,
): Promise<void> {
  const url = new URL(fixture.request.path, client.config.baseUrl);
  if (fixture.operation === 'GET /auth/login') {
    const build = () =>
      client.auth.loginUrl({
        returnTo: url.searchParams.get('return_to') ?? undefined,
        screen: (url.searchParams.get('screen') ?? undefined) as 'register' | undefined,
      });
    if (
      ['auth-login-open-redirect-refused', 'auth-login-retired-return-refused'].includes(fixture.id)
    )
      expect(build).toThrow(ValidationError);
    else {
      const actual = new URL(build());
      expect(actual.pathname).toBe(url.pathname);
      expect([...actual.searchParams].sort()).toEqual([...url.searchParams].sort());
    }
  } else if (fixture.operation === 'POST /auth/logout') {
    expect(new URL(client.auth.logoutUrl()).pathname).toBe('/auth/logout');
    if (fixture.response.status === 403) {
      expect(response.headers.getSetCookie()).toEqual([]);
      expect(fixture.response.bodyKind).toBe('empty');
      return;
    }
    const secure = fixture.scenario === 'auth_trusted' ? '' : '; Secure';
    expect(response.headers.getSetCookie()).toEqual([
      ...(fixture.response.status === 503
        ? []
        : [`cma_session=; Path=/; HttpOnly${secure}; SameSite=Lax; Max-Age=0`]),
      `cma_signed_out=1000; Path=/; HttpOnly${secure}; SameSite=Lax; Max-Age=2592000`,
    ]);
  } else if (
    fixture.operation === 'GET /api/v1/triggers/public/{public_id}/button/{placement_id}' ||
    fixture.operation === 'POST /api/v1/triggers/public/{public_id}/open/{placement_id}'
  ) {
    expect(fixture.response.headers['cache-control']).toBe('private, no-store');
    if (fixture.response.status === 403) {
      expect(fixture.response.bodyKind).toBe('empty');
      expect(response.headers.has('location')).toBe(false);
      expect(response.headers.has('set-cookie')).toBe(false);
      return;
    }
    if (fixture.request.method === 'GET') {
      expect(fixture.response.status).toBe(200);
      expect(fixture.response.bodyKind).toBe('text');
      expect(response.headers.get('content-type')).toContain('text/html');
      expect(response.headers.get('content-security-policy')).toContain(
        'frame-ancestors https://docs.example;',
      );
      expect(response.headers.has('set-cookie')).toBe(false);
      expect(fixture.response.body).toContain('target="_top"');
      expect(fixture.response.body).toContain(
        'action="' + url.pathname.replace('/button/', '/open/') + '"',
      );
      return;
    }
    expect(response.headers.getSetCookie()).toEqual([
      '__Host-cma_entry_pub_example=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict; Secure',
    ]);
    expect(fixture.response.headers.location).toBe('/t/pub_example/plc_readme');
  } else if (fixture.operation === 'GET /api/v1/triggers/public/{public_id}/open/{placement_id}') {
    const parts = url.pathname.split('/');
    expect(parts[5]).toBeTruthy();
    expect(parts[6]).toBe('open');
    expect(parts[7]).toMatch(/^plc_/);
    expect(fixture.response.headers.location).toBe(`/t/${parts[5]}/${parts[7]}`);
    expect(fixture.response.headers['cache-control']).toBe('private, no-store');
    expect(fixture.response.headers['set-cookie']).toContain('Max-Age=0');
  } else {
    expect(fixture.operation).toBe('GET /auth/callback');
    // The callback is consumed by CMA's server, never by an SDK-issued token exchange.
    expect(url.pathname).toBe('/auth/callback');
  }
  if (fixture.response.status >= 400) {
    const problem = await errorFromResponse(response);
    expect(problem).toBeInstanceOf(ApiError);
    expect(problem).toMatchObject({
      status: fixture.response.status,
      code: (fixture.response.body as { code?: string }).code,
    });
  } else {
    expect(fixture.response.status).toBe(303);
    expect(fixture.response.headers.location).toMatch(/^\/(?!\/)/);
    expect(fixture.response.bodyKind).toBe('empty');
  }
}
