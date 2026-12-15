import type { Page } from '@playwright/test';

/** DOM publication plus a rendering opportunity, independent of assertion polling. */
export async function observeAgentOpening(
  page: Page,
  options: { startOnClick: boolean; expectedDraft: string },
) {
  await page.addInitScript(({ startOnClick, expectedDraft }) => {
    const prefix = 'cma:agent-open:';
    if (!startOnClick) performance.mark(prefix + 'start', { startTime: 0 });
    let scheduled = false;
    const mark = (name: string) => {
      if (performance.getEntriesByName(prefix + name).length === 0) performance.mark(prefix + name);
    };
    const observe = () => {
      if (scheduled) return;
      scheduled = true;
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          scheduled = false;
          const surface = document.querySelector('.agent-surface');
          const editor = surface?.querySelector<HTMLTextAreaElement>('textarea');
          if (!surface || !editor) return;
          mark('meaningfulPaint');
          if (!editor.disabled) mark('editorEnabled');
          const send = surface.querySelector<HTMLButtonElement>(
            'button[aria-label="Send message"]',
          );
          if (send && !send.disabled) mark('inputReady');
          const notice = surface.querySelector('.agent-surface__history-notice');
          const visible = (element: Element) =>
            element.getClientRects().length > 0 &&
            getComputedStyle(element).visibility === 'visible';
          if (
            performance.getEntriesByName(prefix + 'start').length > 0 &&
            !notice &&
            visible(editor) &&
            !editor.matches(':disabled') &&
            !editor.readOnly &&
            editor.value === expectedDraft &&
            send &&
            visible(send) &&
            !send.matches(':disabled, [aria-disabled="true"]') &&
            Array.from(surface.querySelectorAll('.message__body p')).some(
              (paragraph) =>
                paragraph.textContent === 'Previous recorded answer' && visible(paragraph),
            )
          ) {
            mark('renderedReady');
          }
          if (surface.textContent?.includes('Previous recorded answer')) {
            mark('content');
            if (!notice || notice.getAttribute('data-presence') === 'exiting')
              mark('historyPublished');
            if (!notice) mark('historyComplete');
          }
        }),
      );
    };
    new MutationObserver(observe).observe(document, {
      subtree: true,
      childList: true,
      attributes: true,
      characterData: true,
    });
    document.addEventListener('input', observe, true);
    if (!startOnClick) return;
    document.addEventListener(
      'click',
      (event) => {
        if (
          event.target instanceof Element &&
          event.target.closest('a[href="/agents/agt_contract"]')
        ) {
          for (const entry of performance.getEntriesByType('mark'))
            if (entry.name.startsWith(prefix)) performance.clearMarks(entry.name);
          performance.mark(prefix + 'start');
        }
      },
      true,
    );
  }, options);
}

export async function agentOpeningTimings(page: Page) {
  return page.evaluate(() => {
    const prefix = 'cma:agent-open:';
    const entries = performance
      .getEntriesByType('mark')
      .filter((entry) => entry.name.startsWith(prefix));
    const start = entries.find((entry) => entry.name === prefix + 'start')?.startTime ?? 0;
    return Object.fromEntries(
      entries.map((entry) => [entry.name.slice(prefix.length), entry.startTime - start]),
    );
  });
}

/** Include initial scripts, styles, fonts and lazy chunks alongside the API waterfall. */
export async function agentOpeningResources(page: Page) {
  return page.evaluate(() => ({
    navigation: performance.getEntriesByType('navigation').map((entry) => {
      const navigation = entry as PerformanceNavigationTiming;
      return {
        domContentLoadedMs: navigation.domContentLoadedEventEnd,
        loadMs: navigation.loadEventEnd,
      };
    }),
    resources: performance.getEntriesByType('resource').map((entry) => {
      const resource = entry as PerformanceResourceTiming;
      return {
        path: new URL(resource.name).pathname,
        type: resource.initiatorType,
        startMs: resource.startTime,
        endMs: resource.responseEnd,
        bytes: resource.encodedBodySize,
      };
    }),
  }));
}
