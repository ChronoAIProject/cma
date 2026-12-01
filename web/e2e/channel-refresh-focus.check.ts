import { expect, test, type Locator, type Page } from '@playwright/test';
import { teamChannel } from '../build/fixtures/eventGateway';
import { activityPage, setupActivity, setupChannelList } from './redesign-channel.fixture';

function holdRead() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

async function expectFocusRing(refresh: Locator, name: string) {
  await expect(refresh).toHaveAccessibleName(name);
  await expect(refresh).toBeFocused();
  await expect(refresh).toHaveCSS('box-shadow', /^(?!none$).+/);
}

async function repeatActivation(page: Page) {
  await page.keyboard.press('Enter');
  await page.keyboard.press('Space');
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL channel refresh retains keyboard focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 1000 });
      const { state, boundary, browserErrors } = await setupChannelList(page, baseURL!, theme);
      const sidebar = page.getByRole('region', { name: 'Channels', exact: true });
      const name = 'Refresh channels';
      const refresh = sidebar.getByRole('button', { name, exact: true });
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await expect(sidebar.getByRole('treeitem')).toHaveCount(2);
      await refresh.focus();
      await page.keyboard.press('Tab');
      await page.keyboard.press('Shift+Tab');
      await expectFocusRing(refresh, name);

      let reads = 0;
      let reply: { outcome: 'populated' | 'failure' | 'empty'; pending: Promise<void> };
      await page.route('**/v1/channels', async (route) => {
        expect(route.request().method()).toBe('GET');
        reads++;
        const { outcome, pending } = reply;
        await pending;
        if (outcome === 'failure') {
          return route.fulfill({ status: 503, json: { detail: 'Channel list unavailable' } });
        }
        return route.fulfill({
          json: { items: outcome === 'empty' ? [] : [teamChannel], next_cursor: null },
        });
      });
      for (const [index, outcome] of (['populated', 'failure', 'empty'] as const).entries()) {
        const hold = holdRead();
        reply = { outcome, pending: hold.pending };
        await page.keyboard.press('Enter');
        try {
          await expect.poll(() => reads).toBe(index + 1);
          await expect(refresh).toBeDisabled();
          await expectFocusRing(refresh, name);
          await repeatActivation(page);
          expect(reads).toBe(index + 1);
          if (outcome === 'populated')
            await page.screenshot({ path: info.outputPath('channels-refresh-pending.png') });
        } finally {
          hold.release();
        }
        await expect(refresh).toBeEnabled();
        await expectFocusRing(refresh, name);
        if (outcome === 'populated') {
          const first = sidebar.getByRole('treeitem', { name: /^Team workspace/ });
          await expect(first).toBeVisible();
          await page.keyboard.press('Tab');
          await expect(first).toBeFocused();
          await page.keyboard.press('Shift+Tab');
          await expectFocusRing(refresh, name);
        } else if (outcome === 'failure') {
          await expect(sidebar.getByRole('alert')).toContainText('Channel list unavailable');
          await expect(sidebar.getByRole('treeitem')).toHaveCount(1);
        } else {
          await expect(sidebar.getByText('No channels yet.')).toBeVisible();
          await expect(sidebar.getByRole('alert')).toHaveCount(0);
        }
      }
      expect(reads).toBe(3);
      expect(state.writes).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(browserErrors).toEqual([]);
    });

    test(`LOCAL activity refresh retains keyboard focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 1000 });
      const { view, state, boundary, browserErrors } = await setupActivity(page, baseURL!, theme);
      const name = 'Refresh activity';
      const refresh = view.getByRole('button', { name, exact: true });
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await refresh.focus();
      await page.keyboard.press('Tab');
      const next = view.locator('summary').first();
      await expect(next).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expectFocusRing(refresh, name);

      const startingReads = state.reads.length;
      for (const [index, outcome] of ['success', 'failure', 'retry'].entries()) {
        const hold = holdRead();
        state.hold = hold.pending;
        state.transportFailure = outcome === 'failure';
        const snapshot = activityPage();
        const eventId = outcome === 'retry' ? 'retried-event' : 'refreshed-event';
        state.snapshot = {
          ...snapshot,
          items: snapshot.items.map((event) => ({ ...event, event_id: eventId })),
        };
        await page.keyboard.press('Enter');
        try {
          await expect.poll(() => state.reads.length).toBe(startingReads + index + 1);
          await expect(refresh).toBeDisabled();
          await expectFocusRing(refresh, name);
          await repeatActivation(page);
          if (outcome === 'failure')
            await page.screenshot({ path: info.outputPath('activity-refresh-pending.png') });
          expect(state.reads).toHaveLength(startingReads + index + 1);
        } finally {
          hold.release();
        }
        await expect(refresh).toBeEnabled();
        await expectFocusRing(refresh, name);
        await expect(
          view.getByText(outcome === 'failure' ? 'Live activity disconnected' : 'Live activity', {
            exact: true,
          }),
        ).toBeVisible();
        await expect(view.getByText(eventId)).toBeVisible();
      }
      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();
      expect(state.reads).toHaveLength(startingReads + 3);
      expect(state.writes).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(browserErrors).toEqual([]);
    });
  }
}
