import { writeFileSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';
import { preparationFixture } from './preparation-simplification.fixture';

function sampleGeometry(page: Page) {
  return page.evaluate(() => {
    const visible = (selector: string, root: ParentNode = document) =>
      [...root.querySelectorAll(selector)].find((element) => element.getClientRects().length > 0);
    const box = (element: Element | undefined) => {
      if (!element) return null;
      const { x, y, width, height } = element.getBoundingClientRect();
      return { x, y, width, height };
    };
    const setup = visible('[data-preparation-frame]');
    const conversation = visible('[data-active-conversation]');
    const surface = setup ?? conversation ?? document;
    const headerElement = visible('header', surface);
    const titleElement = headerElement?.querySelector('h1');
    const titleText =
      titleElement && document.createTreeWalker(titleElement, NodeFilter.SHOW_TEXT).nextNode();
    const titleRange = document.createRange();
    if (titleText) titleRange.selectNodeContents(titleText);
    const title = titleText ? titleRange.getBoundingClientRect() : null;
    const editor = visible(setup ? '[data-preparation-composer]' : '.agent-composer__box', surface);
    const columnElement = visible(setup ? '[data-preparation-column]' : '.message-stream', surface);
    const column = box(columnElement);
    if (column && columnElement) {
      const style = getComputedStyle(columnElement);
      column.x += parseFloat(style.paddingLeft);
      column.width -= parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
    }
    return {
      path: location.pathname,
      stage: setup ? (editor?.hasAttribute('inert') ? 'handoff' : 'setup') : 'conversation',
      status: conversation?.querySelector('.agent-toolbar__status')?.textContent ?? null,
      header: box(headerElement),
      title: title ? { x: title.x, y: title.y } : null,
      mascot: box(headerElement && visible('.agent-mascot__artwork', headerElement)),
      column,
      composer: box(editor),
      value: editor?.querySelector('textarea')?.value ?? null,
      inertPlaceholder: editor?.hasAttribute('inert') ?? false,
    };
  });
}

const draftText = Array.from({ length: 30 }, (_, index) => `Follow-up line ${index + 1}`).join(
  '\n',
);
for (const width of [390, 768, 1024, 1440]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const draft of ['', draftText]) {
      test(`LOCAL Setup layout at ${width}px in ${theme} with ${draft ? '30 draft lines' : 'an empty draft'}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const local = await preparationFixture(page, baseURL!);
        // Keep the fixture's quiet stream open so its disconnect notice cannot shift the transcript.
        await page.route('**/api/v1/agui/events?*', () => {});
        const agentPath = `/agents/${local.boundary.agent.id}`;
        let releaseDetail!: () => void;
        const detailMayFinish = new Promise<void>((resolve) => {
          releaseDetail = resolve;
        });
        await page.route(`**/api/v1${agentPath}`, async (route) => {
          if (route.request().method() === 'GET' && new URL(page.url()).pathname === agentPath)
            await detailMayFinish;
          await route.fallback();
        });
        await page.goto('/agent-manager');
        await page
          .getByRole('textbox', { name: 'Your task', exact: true })
          .fill('Review the sample plan.');
        await page.evaluate(() => document.fonts.ready);
        await page.getByRole('button', { name: 'Start task', exact: true }).click();
        const followup = page.getByRole('textbox', { name: 'Follow-up message', exact: true });
        await expect(followup).toBeVisible();
        if (width === 390) {
          await expect(page.getByRole('button', { name: 'Show navigation' })).toBeVisible();
          await expect(page.getByRole('button', { name: 'New agent', exact: true })).toHaveCount(0);
        }
        const beforeEditing = await sampleGeometry(page);
        if (draft) await followup.fill(draft);
        const initial = await sampleGeometry(page);
        const samples = [{ ms: 0, ...initial }];
        const phases = new Set<string>();
        const capture = async (phase: string) => {
          if (phases.has(phase)) return;
          phases.add(phase);
          await page.screenshot({ path: info.outputPath(`${phase}.png`), animations: 'disabled' });
        };
        await capture('start');
        let readyAt: number | undefined;
        try {
          for (let ms = 250; ms <= 16_000; ms += 250) {
            if (ms === 4_000) local.bind();
            if (ms === 7_000) releaseDetail();
            if (ms === 9_000) local.complete();
            await page.clock.runFor(250);
            const current = await sampleGeometry(page);
            samples.push({ ms, ...current });
            if (current.stage === 'handoff') await capture('handoff');
            if (/^Ready/.test(current.status ?? '') && current.value === draft) {
              readyAt ??= ms;
              if (ms >= readyAt + 750) break;
            }
          }
        } finally {
          releaseDetail();
        }
        await capture('ready');
        writeFileSync(
          info.outputPath('geometry.json'),
          JSON.stringify(
            { width, theme, draft: draft ? 30 : 0, beforeEditing, readyAt, samples },
            null,
            2,
          ),
        );
        expect(readyAt).toBeDefined();
        expect(initial.composer).not.toBeNull();
        expect(initial.column).not.toBeNull();
        expect(initial.header).not.toBeNull();
        const drift = samples.filter(
          (row) =>
            row.composer?.y !== initial.composer?.y ||
            row.composer?.x !== initial.composer?.x ||
            row.composer?.width !== initial.composer?.width ||
            row.composer?.height !== initial.composer?.height ||
            row.column?.x !== initial.column?.x ||
            row.column?.width !== initial.column?.width ||
            row.column?.y !== initial.column?.y ||
            JSON.stringify(row.header) !== JSON.stringify(initial.header) ||
            row.title?.x !== initial.title?.x ||
            row.title?.y !== initial.title?.y ||
            row.mascot?.x !== initial.mascot?.x ||
            row.mascot?.y !== initial.mascot?.y ||
            row.mascot?.width !== 48 ||
            row.mascot?.height !== 48,
        );
        expect(drift).toEqual([]);
        const handoff = samples.filter((row) => row.stage === 'handoff');
        expect(handoff.length).toBeGreaterThan(0);
        expect(handoff.every((row) => row.inertPlaceholder && row.value === null)).toBe(true);
        await expect(page.getByText(/removes the environment and all Agents/)).toHaveCount(0);
        expect(local.creates).toHaveLength(1);
        expect(local.boundary.writes).toEqual([]);
      });
    }
  }
}
