import { expect, test } from '@playwright/test';
import { channelActivity, teamChannel } from '../../build/fixtures/eventGateway';
import { fixtureReply } from '../../build/devFixtures';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`retained activity pages use only the history cursor at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const writes: string[] = [];
      const browserErrors: string[] = [];
      page.on('pageerror', (error) => browserErrors.push(error.message));
      await page.route('**/*', (route) => {
        const request = route.request();
        const url = new URL(request.url());
        if (url.origin !== baseURL) return route.abort();
        if (url.pathname.startsWith('/api/event-gateway/') && request.method() !== 'GET') {
          writes.push(request.method());
          return route.abort();
        }
        const reply = fixtureReply(request.method(), url.pathname, url.search);
        if (!reply) return route.continue();
        if ('stream' in reply)
          return route.fulfill({ contentType: 'text/event-stream', body: reply.stream });
        return route.fulfill({ status: reply.status, json: reply.json });
      });
      let snapshotReads = 0;
      await page.route('**/api/event-gateway/**/activity/stream', (route) => {
        snapshotReads++;
        const snapshot = { ...channelActivity, has_more: true, cursor: 'stream-only' };
        return route.fulfill({
          contentType: 'text/event-stream',
          body:
            `event: activity\ndata: ${JSON.stringify(snapshot)}\n\n` +
            `event: activity\ndata: ${JSON.stringify(snapshot)}\n\n`,
        });
      });
      const params: string[] = [];
      let range = { from: '', until: '' };
      const activity = {
        ...channelActivity.items[0]!,
        source: { type: 'custom', route_id: 'fixture-route' },
        consumers: [],
        actor: { id: 'redacted', kind: 'human' },
      };
      const ref = (id: string) => ({
        history_event_id: id,
        activity: { ...activity, event_id: id },
        detail_incomplete: false,
        detail_truncated: false,
        legacy_partial: false,
      });
      await page.route('**/api/event-gateway/**/activity/history?*', (route) => {
        const { search, searchParams } = new URL(route.request().url());
        params.push(search);
        const cursor = searchParams.get('cursor');
        if (!cursor) range = { from: searchParams.get('from')!, until: searchParams.get('until')! };
        if (params.length === 2) return route.fulfill({ status: 503, json: {} });
        return route.fulfill({
          json: {
            items: cursor ? [ref('history-one'), ref('history-two')] : [ref('history-one')],
            next_cursor: cursor ? null : 'history-only',
            has_more: !cursor,
            range,
            coverage: {
              complete_event_enumeration: false,
              retained_from: range.from,
              current_summaries: true,
              gaps: ['capture_gap'],
            },
          },
        });
      });
      await page.goto('/event-gateway');
      const row = page.getByRole('treeitem', { includeHidden: true }).filter({
        hasText: teamChannel.definition.name,
      });
      await expect(row).toBeAttached();
      if (!(await row.isVisible()))
        await page.getByRole('button', { name: 'Show navigation' }).click();
      await page.getByRole('treeitem', { name: new RegExp(teamChannel.definition.name) }).click();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.getByRole('button', { name: 'Activity', exact: true }).click();
      const history = page.getByRole('region', { name: 'Retained activity' });
      const action = history.getByRole('button');
      await action.focus();
      await action.press('Enter');
      await expect(history.getByText('history-one', { exact: true })).toBeVisible();
      await expect(action).toBeFocused();
      await action.press('Enter');
      await expect(
        history.getByText('Activity history could not be loaded. Try again.'),
      ).toBeVisible();
      await expect(history.getByText('history-one', { exact: true })).toBeVisible();
      await action.press('Enter');
      await expect(history.getByText('history-two', { exact: true })).toBeVisible();
      await expect(history.getByText('history-one', { exact: true })).toHaveCount(1);
      await expect(action).toBeFocused();
      await expect(action).toHaveAttribute('aria-disabled', 'true');
      expect(params).toEqual([
        expect.stringMatching(/^\?from=.*&until=/),
        '?cursor=history-only',
        '?cursor=history-only',
      ]);
      expect(snapshotReads).toBeGreaterThan(0);
      expect(writes).toEqual([]);
      expect(browserErrors).toEqual([]);
    });
  }
}
