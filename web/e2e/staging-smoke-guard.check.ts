import { createServer } from 'node:http';
import { expect, test } from '@playwright/test';
import { readOnlyGuard } from './security';
import { allowStagingUsageReads } from './staging-smoke-usage';

for (const admin of [true, false]) {
  test(`LOCAL staging smoke guards ${admin ? 'Operations' : 'Usage'} report requests`, async ({
    context,
    page,
  }) => {
    const received: string[] = [];
    const prefix = `/api/v1/${admin ? 'admin/' : ''}usage/metrics`;
    const other = `/api/v1/${admin ? '' : 'admin/'}usage/metrics`;
    const view = `${prefix}/initial/view`;
    const report = `${prefix}/initial/reports/umr_${'0'.repeat(32)}`;
    const server = createServer((request, response) => {
      if (request.url === '/') {
        response.setHeader('Content-Type', 'text/html');
        response.end('<!doctype html><title>Local report guard</title>');
        return;
      }
      if (request.url === '/favicon.ico') {
        response.writeHead(204).end();
        return;
      }
      request.resume();
      received.push(`${request.method} ${request.url}`);
      if (request.headers['x-fixture-redirect'] === 'yes') {
        response.writeHead(307, { Location: '/api/v1/sandboxes' }).end();
        return;
      }
      response.writeHead(request.url === view ? 202 : 200, { 'Content-Type': 'application/json' });
      response.end('{}');
    });
    await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
    try {
      const address = server.address();
      if (!address || typeof address === 'string')
        throw new Error('Local report guard port missing');
      const origin = `http://127.0.0.1:${address.port}`;
      const blocked: string[] = [];
      await readOnlyGuard(context, blocked);
      await allowStagingUsageReads(page, origin, admin, blocked);
      await page.goto(origin);

      const selection = JSON.stringify({ selection: { refresh: false }, projection: {} });
      const send = (path: string, body = selection, method = 'POST', redirect = false) =>
        page.evaluate(
          async ({ path, body, method, redirect }) => {
            try {
              const response = await fetch(path, {
                method,
                body: method === 'GET' ? undefined : body,
                headers: {
                  'Content-Type': 'application/json',
                  ...(redirect ? { 'X-Fixture-Redirect': 'yes' } : {}),
                },
                mode: 'same-origin',
              });
              await response.text();
              return response.status;
            } catch {
              return 'blocked';
            }
          },
          { path, body, method, redirect },
        );

      // The initial view may enqueue a report as part of normal page load.
      expect(await send(view)).toBe(202);
      expect(await send(report, '{}')).toBe(200);
      expect(await send(`${prefix}/view?window=7d&refresh=false`, '', 'GET')).toBe(501);
      expect(blocked).toEqual([]);

      for (const path of [
        `${other}/initial/view`,
        `${prefix}/initial/reports`,
        `${prefix}/initial/reports/invalid`,
        `${prefix}/reports`,
        `${view}?unexpected=1`,
        '/api/v1/sandboxes',
      ])
        expect(await send(path)).toBe('blocked');
      expect(await send(view, '{"selection":{"refresh":true}}')).toBe('blocked');
      expect(await send(view, 'invalid JSON')).toBe('blocked');
      expect(await send(`${prefix}/view?refresh=true`, '', 'GET')).toBe('blocked');
      expect(await send('/api/v1/sandboxes', '', 'DELETE')).toBe('blocked');
      expect(await send(view, selection, 'POST', true)).toBe('blocked');

      const otherPage = await context.newPage();
      await otherPage.goto(origin);
      expect(
        await otherPage.evaluate(async (path) => {
          try {
            await fetch(path, { method: 'POST' });
            return 'sent';
          } catch {
            return 'blocked';
          }
        }, view),
      ).toBe('blocked');
      await otherPage.close();
      expect(received).toEqual([`POST ${view}`, `POST ${report}`, `POST ${view}`]);
      expect(blocked).toHaveLength(12);
    } finally {
      server.closeAllConnections();
      await new Promise<void>((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve())),
      );
    }
  });
}
