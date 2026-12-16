import type { Page, TestInfo } from '@playwright/test';

export async function startUsageResizeEvidence(page: Page, info: TestInfo) {
  await page.addInitScript(() => {
    const evidence: unknown[] = [];
    const recent: unknown[] = [];
    const BrowserResizeObserver = window.ResizeObserver;
    let nextObserver = 0;

    class RecordedResizeObserver extends BrowserResizeObserver {
      constructor(callback: ResizeObserverCallback) {
        const observerId = ++nextObserver;
        const created = new Error().stack?.split('\n').slice(0, 5);
        super((entries, observer) => {
          recent.push({
            time: performance.now(),
            observerId,
            created,
            entries: entries.map(({ target, contentRect }) => ({
              tag: target.localName,
              classes: [...target.classList],
              width: contentRect.width,
              height: contentRect.height,
            })),
          });
          if (recent.length > 32) recent.shift();
          callback(entries, observer);
        });
      }
    }

    window.ResizeObserver = RecordedResizeObserver;
    window.addEventListener('error', (event) => {
      if (event.message !== 'ResizeObserver loop completed with undelivered notifications.') return;
      evidence.push({ time: performance.now(), warning: event.message, recent: [...recent] });
      const selectors = [
        '.usage-dialog',
        '.usage-allocation-chart__plot',
        '.usage-allocation-chart__plot .recharts-surface',
        '.usage-inventory-table',
        '[role="listbox"]',
      ];
      let remaining = 5;
      const recordFrame = () => {
        const layout = selectors.map((selector) => {
          const node = document.querySelector(selector);
          if (!node) return { selector };
          const { x, y, width, height } = node.getBoundingClientRect();
          return { selector, x, y, width, height };
        });
        const visibleAlerts = Array.from(
          document.querySelectorAll('.usage-dialog [role="alert"]'),
        ).filter((alert) => alert.getClientRects().length > 0);
        evidence.push({ time: performance.now(), layout, alertCount: visibleAlerts.length });
        if (--remaining > 0) requestAnimationFrame(recordFrame);
      };
      requestAnimationFrame(recordFrame);
    });
    Object.defineProperty(window, 'usageResizeEvidence', { value: evidence });
  });

  const tracing = page.context().tracing;
  const trace = info.outputPath('usage-resize-trace.zip');
  await tracing.start({ screenshots: true, snapshots: true });
  return async () => {
    const evidence: unknown = await page.evaluate(() => Reflect.get(window, 'usageResizeEvidence'));
    await info.attach('usage-resize-evidence', {
      body: JSON.stringify(evidence, null, 2),
      contentType: 'application/json',
    });
    await tracing.stop({ path: trace });
    await info.attach('usage-resize-trace', { path: trace, contentType: 'application/zip' });
  };
}
