import { expect, type Page, type TestInfo } from '@playwright/test';

const anchorNames = [
  'phase x',
  'phase y',
  'elapsed clock x',
  'elapsed clock y',
  'View activity x',
  'View activity y',
  'composer y',
  'composer height',
];

export async function activityAnchors(page: Page) {
  return page.evaluate(() => {
    const bounds = (selector: string) => document.querySelector(selector)!.getBoundingClientRect();
    const status = bounds('.thinking [role="status"]');
    const clock = bounds('.thinking__elapsed');
    const toggle = bounds('.thinking button[aria-expanded]');
    const composer = bounds('.agent-composer');
    return [status.x, status.y, clock.x, clock.y, toggle.x, toggle.y, composer.y, composer.height];
  });
}

export async function observeActivityShifts(page: Page) {
  const observer = await page.evaluateHandle(() => {
    if (!PerformanceObserver.supportedEntryTypes.includes('layout-shift')) return;
    let cls = 0;
    const watch = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        const shift = entry as PerformanceEntry & { hadRecentInput: boolean; value: number };
        if (!shift.hadRecentInput) cls += shift.value;
      }
    });
    watch.observe({ type: 'layout-shift' });
    return () => {
      watch.disconnect();
      return cls;
    };
  });
  return async () => {
    const cls = await observer.evaluate(async (finish) => {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      return finish?.();
    });
    await observer.dispose();
    if (cls !== undefined) expect(cls).toBeLessThanOrEqual(0.01);
  };
}

export async function expectStableActivity(page: Page, before: number[]) {
  const after = await activityAnchors(page);
  for (const [i, value] of before.entries())
    expect(Math.abs(value - after[i]!), anchorNames[i]).toBeLessThanOrEqual(1);
  await expect(page.locator('.thinking [role="status"]')).toHaveCount(1);
  await expect(page.locator('.active-thinking')).toHaveCSS('transform', 'none');
}

export async function checkActivityLayout(page: Page, info: TestInfo, name: string) {
  const scroller = page.locator('.agent-surface__conversation');
  const resize = async (width: number) => {
    await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
    await page.waitForFunction((expected) => innerWidth === expected, width);
    await page.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
  };
  for (const width of [1440, 390, 320]) {
    await resize(width);
    const before = await activityAnchors(page);
    await scroller.evaluate((element) => {
      element.scrollTop = 0;
      element.dispatchEvent(new Event('scroll'));
    });
    await expectStableActivity(page, before);
    await expect
      .poll(() =>
        page.evaluate(() => {
          const dock = document.querySelector('.thinking')!.getBoundingClientRect();
          const history = document
            .querySelector('.agent-surface__conversation')!
            .getBoundingClientRect();
          const composer = document.querySelector('.agent-composer')!.getBoundingClientRect();
          return (
            history.height > 0 &&
            history.bottom <= dock.top + 1 &&
            dock.bottom <= composer.top + 1 &&
            dock.left >= 0 &&
            dock.right <= innerWidth &&
            document.documentElement.scrollWidth <= innerWidth + 1
          );
        }),
      )
      .toBe(true);
    await page.screenshot({
      path: info.outputPath(`${name}-${width}.png`),
      animations: 'disabled',
    });
  }
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(page.locator('.thinking')).toBeVisible();
  await resize(1440);
}
