import { expect, type Page, type TestInfo } from '@playwright/test';
import { homeSimplificationFixture } from './home-simplification.fixture';

type PreviewCase = {
  readonly width: number;
  readonly theme: 'light' | 'dark';
  readonly outcome: 'ready' | 'none' | 'error';
};

type PreviewLayout = {
  firstOpacity: number;
  rowOpacity: number;
  drift: number;
  help: number;
  secondRow: number;
  cls: number;
  stable: boolean;
  sampled: boolean;
};

export const previewCases: PreviewCase[] = [1440, 390].flatMap((width) =>
  (['light', 'dark'] as const).flatMap((theme) =>
    (['ready', 'none', 'error'] as const).map((outcome) => ({ width, theme, outcome })),
  ),
);
previewCases.push({ width: 280, theme: 'light', outcome: 'ready' });

export async function checkHeldHomeReply(
  page: Page,
  baseURL: string,
  info: TestInfo,
  { width, theme, outcome }: PreviewCase,
) {
  const draft = 'Keep this task while checking the reply.';
  const text = 'A real recorded reply: 中文 <sample> — synthetic findings.';
  const appendedAt = '2026-11-22T05:55:00Z';
  await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const local = await homeSimplificationFixture(page, baseURL);
  if (width === 280) local.boundary.sandbox.status = 'rotating';
  await page.addInitScript(
    ({ theme, draft, selectors }) => {
      localStorage.setItem('cma:appearance', theme);
      const scope = JSON.stringify([location.origin, 'local-owner', null, null]);
      sessionStorage.setItem(
        'cma:task-draft:' + scope,
        JSON.stringify({ version: 1, text: draft }),
      );
      let initial: Element[] | undefined;
      let boxes: DOMRect[] = [];
      let start = Infinity;
      const result: PreviewLayout = {
        firstOpacity: -1,
        rowOpacity: -1,
        drift: 0,
        help: 0,
        secondRow: 0,
        cls: 0,
        stable: true,
        sampled: false,
      };
      const record = (entries: PerformanceEntry[]) => {
        for (const entry of entries as (PerformanceEntry & {
          hadRecentInput: boolean;
          value: number;
        })[])
          if (entry.startTime >= start && !entry.hadRecentInput) result.cls += entry.value;
      };
      const observer = new PerformanceObserver((entries) => record(entries.getEntries()));
      observer.observe({ type: 'layout-shift' });
      const effectiveOpacity = (element: Element) => {
        let opacity = 1;
        for (let node: Element | null = element; node; node = node.parentElement)
          opacity *= Number(getComputedStyle(node).opacity);
        return opacity;
      };
      const sample = (time: number) => {
        const home = document.querySelector('[data-task-home]');
        if (home?.getClientRects().length && result.firstOpacity < 0)
          result.firstOpacity = effectiveOpacity(home);
        const rows = [...document.querySelectorAll('.task-crew__card')];
        const groups = selectors.map((selector) => [...document.querySelectorAll(selector)]);
        if (rows.length === 3 && groups.every((group) => group.length > 0)) {
          const nodes = [...rows, ...groups.flat()];
          const current = nodes.map((node) => node.getBoundingClientRect());
          if (!initial) {
            initial = nodes;
            boxes = current;
            start = time;
            result.sampled = true;
            result.rowOpacity = effectiveOpacity(rows[0]!);
          }
          result.stable &&=
            initial.length === nodes.length &&
            nodes.every((node, index) => node === initial?.[index]);
          for (const [index, rect] of current.entries()) {
            const before = boxes[index];
            if (!before) continue;
            const drift = Math.max(
              ...(['x', 'y', 'width', 'height'] as const).map((key) =>
                Math.abs(rect[key] - before[key]),
              ),
            );
            result.drift = Math.max(result.drift, drift);
            if (index === 1) result.secondRow = Math.max(result.secondRow, drift);
            if (nodes[index]?.matches('.task-help-link'))
              result.help = Math.max(result.help, drift);
          }
        } else if (initial) result.stable = false;
        requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
      Object.assign(window, {
        readPreviewLayout: () => (record(observer.takeRecords()), result),
      });
    },
    {
      theme,
      draft,
      selectors: [
        '.task-home__composer',
        '.task-home__footer',
        '.task-crew',
        '[data-task-home] > .task-help-link',
        '.task-crew__card strong',
        '.task-crew__top > :nth-child(2)',
      ],
    },
  );
  let release!: () => void;
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const id = local.boundary.agent.id;
  await page.route(`**/api/v1/agents/${id}/reply-preview`, async (route) => {
    expect(route.request().method()).toBe('GET');
    local.previews.push(id);
    await held;
    return route.fulfill(
      outcome === 'error'
        ? { status: 503, json: { code: 'unavailable' } }
        : {
            json: {
              status: outcome,
              agent_id: id,
              source_through_seq: 9,
              latest_assistant_reply:
                outcome === 'none'
                  ? null
                  : {
                      text,
                      truncated: false,
                      message_sequence: 3,
                      turn_sequence: 1,
                      appended_at: appendedAt,
                    },
            },
          },
    );
  });
  await page.goto('/');
  const rows = page.locator('.task-crew__card');
  const composer = page.getByRole('textbox', { name: 'Your task' });
  await expect(rows).toHaveCount(3);
  await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
  await expect(composer).toHaveValue(draft);
  await expect.poll(() => local.previews.length).toBe(3);
  await page.evaluate(() => document.fonts.ready);
  const reply = rows.locator('.task-crew__description');
  await expect(reply).toHaveCount(0);
  const measure = () =>
    page.evaluate(() =>
      (window as unknown as { readPreviewLayout(): PreviewLayout }).readPreviewLayout(),
    );
  await expect.poll(async () => (await measure()).sampled).toBe(true);
  const response = page.waitForResponse((item) => item.url().endsWith(`/${id}/reply-preview`));
  release();
  await response;
  if (outcome === 'ready') {
    await expect(reply).toHaveText(text);
    await expect(rows.locator('time')).toHaveAttribute('datetime', appendedAt);
  } else await expect(rows.locator('time')).toHaveCount(0);
  await page.waitForTimeout(700);
  if (outcome !== 'ready') await expect(reply).toHaveCount(0);
  const layout = await measure();
  await info.attach('preview-layout', {
    body: JSON.stringify(layout),
    contentType: 'application/json',
  });
  expect(layout).toMatchObject({
    firstOpacity: 1,
    rowOpacity: 1,
    drift: 0,
    help: 0,
    secondRow: 0,
    cls: 0,
    stable: true,
  });
  if (width === 280) {
    await expect(rows.locator('.task-crew__notice')).toBeVisible();
    expect((await rows.locator('time').boundingBox())!.y).toBeGreaterThan(
      (await reply.boundingBox())!.y,
    );
  }
  await expect(composer).toHaveValue(draft);
  await composer.focus();
  await composer.evaluate((node: HTMLTextAreaElement) => {
    node.setSelectionRange(node.value.length, node.value.length);
  });
  await composer.pressSequentially(' Still editable.');
  await expect(composer).toHaveValue(draft + ' Still editable.');
  await rows.nth(1).focus();
  await page.keyboard.press('Tab');
  await expect(rows.last()).toBeFocused();
  await expect(rows.last()).toHaveCSS('outline-style', 'solid');
  expect(local.previews.sort()).toEqual([id, 'agt_redesign_1', 'agt_redesign_2'].sort());
  expect([
    ...local.writes,
    ...local.boundary.writes,
    ...local.boundary.errors,
    ...local.boundary.unexpected,
  ]).toEqual([]);
}
