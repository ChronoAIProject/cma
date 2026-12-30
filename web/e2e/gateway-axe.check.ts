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

async function expectCaptionContrast(page: Page) {
  const caption = page.locator('.gateway-welcome__diagram > figcaption');
  const proof = await caption.evaluate((element) => {
    const canvas = element.parentElement?.querySelector('.react-flow[inert]');
    if (!canvas || getComputedStyle(canvas).overflow !== 'hidden') return null;
    const clip = canvas.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(element);
    const rects = Array.from(range.getClientRects()).filter(({ width, height }) => width && height);
    const uncovered =
      rects.length > 0 &&
      rects.every(
        (rect) =>
          rect.top >= clip.bottom &&
          [0.1, 0.3, 0.5, 0.7, 0.9].every(
            (x) =>
              document.elementFromPoint(rect.left + x * rect.width, rect.top + rect.height / 2) ===
              element,
          ),
      );

    const rgb = (color: string) => {
      const match = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(color);
      return match ? match.slice(1).map(Number) : null;
    };
    const luminance = (components: number[]) =>
      components.reduce((total, component, index) => {
        const channel = component / 255;
        const linear = channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
        return total + linear * [0.2126, 0.7152, 0.0722][index]!;
      }, 0);
    const foreground = rgb(getComputedStyle(element).color);
    for (let node: Element | null = element; node; node = node.parentElement) {
      const style = getComputedStyle(node);
      if (style.backgroundImage !== 'none' || style.opacity !== '1') break;
      const background = rgb(style.backgroundColor);
      if (foreground && background) {
        const [dark, light] = [luminance(foreground), luminance(background)].sort((a, b) => a - b);
        return { uncovered, ratio: (light! + 0.05) / (dark! + 0.05) };
      }
      if (style.backgroundColor !== 'rgba(0, 0, 0, 0)') break;
    }
    return { uncovered, ratio: null };
  });
  expect(proof?.uncovered, 'caption text is outside the clipped diagram and unobscured').toBe(true);
  expect(proof?.ratio ?? 0, 'actual caption text contrast').toBeGreaterThanOrEqual(4.5);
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
      if (width === 1600) await expectCaptionContrast(page);
      const incompleteContrast = channels.incomplete.filter(({ id }) => id === 'color-contrast');
      const contrastNode = incompleteContrast[0]?.nodes[0];
      const falseOverlap =
        width === 1600 &&
        incompleteContrast.length === 1 &&
        incompleteContrast[0]!.nodes.length === 1 &&
        contrastNode?.target.length === 1 &&
        contrastNode.target[0] === 'figcaption' &&
        contrastNode.failureSummary?.includes('overlapped by another element');
      // The browser check above covers the painted caption. Axe's grid includes the
      // translated viewport outside the inert canvas's clip.
      expect.soft(falseOverlap ? [] : incompleteContrast).toEqual([]);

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
            // Keep the shared shell's mobile title finding in the audit attachment.
            .filter(
              ({ target }) =>
                !(id === 'region' && target.length === 1 && target[0] === '.frame__title'),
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
