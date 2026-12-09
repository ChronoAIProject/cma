import { expect, test, type Locator, type Page } from '@playwright/test';
import axe from 'axe-core';
import { teamChannel } from '../build/fixtures/eventGateway';
import { activityPage, setupChannelList } from './redesign-channel.fixture';

async function scan(page: Page) {
  return page.evaluate(async () => {
    const engine = (window as unknown as { axe: typeof axe }).axe;
    const { violations, incomplete } = await engine.run({
      runOnly: {
        type: 'tag',
        values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa', 'best-practice'],
      },
    });
    const summarize = (results: typeof violations) =>
      results.map(({ id, nodes }) => ({
        id,
        nodes: nodes.map(({ target, failureSummary }) => ({ target, failureSummary })),
      }));
    return { violations: summarize(violations), incomplete: summarize(incomplete) };
  });
}

async function expectLabelInName(grouping: Locator) {
  const results = await grouping.evaluate(async (button) => {
    const engine = (window as unknown as { axe: typeof axe }).axe;
    const { passes, violations } = await engine.run(button, {
      runOnly: ['label-content-name-mismatch'],
    });
    return { passed: passes.map(({ id }) => id), violations: violations.map(({ id }) => id) };
  });
  expect.soft(results).toEqual({ passed: ['label-content-name-mismatch'], violations: [] });
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [390, 1600]) {
    test(`LOCAL Event Gateway axe at ${width}px in ${theme} mode`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      const snapshot = activityPage();
      const fixture = await setupChannelList(
        page,
        baseURL!,
        theme,
        {
          ...snapshot,
          items: [...snapshot.items, { ...snapshot.items[0]!, event_id: 'demo-event-02' }],
        },
        {
          ...teamChannel.definition,
          sources: [{ type: 'custom', auth: { type: 'bearer' } }],
          partition: { version: 1, key: 'event_subject' },
        },
      );
      expect(await page.locator('body').getAttribute('data-ds-dark-theme')).toBe(
        theme === 'dark' ? '' : null,
      );
      const row = page
        .getByRole('region', { name: 'Channels', exact: true })
        .getByRole('treeitem', { name: /^Example team/ });
      await expect(row).toBeVisible();
      await page.addScriptTag({ content: axe.source });
      const channels = await scan(page);

      await fixture.setPhase('selecting channel');
      await row.click();
      const map = page.getByRole('region', { name: 'Delivery map' });
      const settings = map.getByRole('button', { name: /^Channel: Example team/ });
      await expect(settings).toBeVisible();
      const deliveryMap = await scan(page);

      await settings.focus();
      await page.keyboard.press('Enter');
      const editor = page.getByRole('complementary', { name: 'Channel settings', exact: true });
      await expect(editor.getByLabel('Channel name', { exact: true })).toHaveValue('Example team');
      const grouping = editor.getByRole('button', { name: /Group incoming messages by/ });
      await expect(grouping).toHaveText('Each event subject');
      await grouping.scrollIntoViewIfNeeded();
      await expect(grouping).toBeInViewport();
      await expect.soft(grouping).toHaveAccessibleName(/Each event subject/);
      await expectLabelInName(grouping);
      const channelEditor = await scan(page);
      await page.keyboard.press('Escape');
      await expect(settings).toBeFocused();

      await fixture.setPhase('opening Activity');
      const showActivity = map.getByRole('button', { name: 'Activity', exact: true });
      await showActivity.focus();
      await page.keyboard.press('Enter');
      await fixture.setPhase('reading Activity');
      const activityDialog = page.getByRole('complementary');
      await expect(activityDialog.getByText('demo-event-01')).toBeVisible();
      await expect(activityDialog.getByText('demo-event-02')).toBeVisible();
      for (const event of ['demo-event-01', 'demo-event-02']) {
        await expect
          .soft(
            activityDialog.getByRole('region', {
              name: `Response and delivery for Sample task, event ${event}`,
              exact: true,
            }),
          )
          .toHaveCount(1);
      }
      const activity = await scan(page);
      expect.soft(activity.violations.map(({ id }) => id)).not.toContain('landmark-unique');

      await page.keyboard.press('Escape');
      await expect(showActivity).toBeFocused();

      const results = { channels, deliveryMap, channelEditor, activity };
      await info.attach('axe.json', {
        body: JSON.stringify({ version: axe.version, width, theme, results }, null, 2),
        contentType: 'application/json',
      });
      for (const [surface, result] of Object.entries(results)) {
        const violations = result.violations.flatMap(({ id, nodes }) =>
          nodes
            // The shared shell's mobile title and desktop splitter need landmark work.
            // Keep them in the audit attachment while gating on all other nodes.
            .filter(
              ({ target }) =>
                !(
                  id === 'region' &&
                  target.length === 1 &&
                  (target[0] === '.frame__title' || target[0] === '.frame__handle')
                ),
            )
            .map(({ target, failureSummary }) => ({ id, target, failureSummary })),
        );
        expect.soft(violations, surface).toEqual([]);
      }
      expect(fixture.state.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    });
  }
}
