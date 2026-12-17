import { writeFile } from 'node:fs/promises';
import { expect, type Locator, type Page } from '@playwright/test';
import type { AgentResources, SandboxDetail } from '../src/api-client/index';
import { deferred } from '../src/data/testing/deferred.test-support';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { environments, resourceRow } from './resource-lifecycle.fixture';

type Frame = {
  readonly ms: number;
  readonly heading: number[];
  readonly tabs: number[];
  readonly overview?: readonly number[];
  readonly machine?: readonly number[];
  readonly tools?: readonly number[];
  readonly toolDialog?: readonly number[];
};
type Shift = {
  readonly ms: number;
  readonly value: number;
  readonly recentInput: boolean;
  readonly sources: string[];
};

declare global {
  interface Window {
    environmentCapture: { cls: number; frames: Frame[]; shifts: Shift[] };
  }
}

export const writeEnvironmentEvidence = (path: string, evidence: unknown) =>
  writeFile(path, JSON.stringify(evidence));

export function expectStableAnchors(
  label: string,
  before: readonly number[],
  after?: readonly number[],
) {
  const positions = after ?? [];
  expect(positions, `${label} anchor count`).toHaveLength(before.length);
  for (const [index, previous] of before.entries()) {
    const drift = Math.abs(positions[index]! - previous);
    expect(drift, `${label} anchor ${index + 1}`).toBeLessThanOrEqual(1);
  }
}

export async function saveLayout(page: Page, path: string, panel?: 'overview' | 'machine') {
  await page.waitForTimeout(15_000);
  const capture = await page.evaluate(() => window.environmentCapture);
  await writeEnvironmentEvidence(path, capture);
  const mountedAt = capture.frames[0]?.ms ?? Infinity;
  expect(capture.frames.at(-1)?.ms).toBeGreaterThanOrEqual(mountedAt + 15_000);
  const shifts = capture.shifts.filter((shift) => !shift.recentInput && shift.ms >= mountedAt);
  const detailCls = shifts.reduce((total, shift) => total + shift.value, 0);
  expect(detailCls, 'Environment CLS after mount').toBeLessThanOrEqual(0.01);
  const anchorCounts = { heading: 4, tabs: 4, overview: 5, machine: 3 };
  for (const section of ['heading', 'tabs', ...(panel ? [panel] : [])] as const) {
    const samples = capture.frames.map((frame) => frame[section]);
    const initial = samples.find(Boolean) ?? [];
    expect(initial, `${section} anchor count`).toHaveLength(anchorCounts[section]);
    for (const sample of samples)
      if (sample || section !== 'machine') expectStableAnchors(section, initial, sample);
  }
  return capture;
}

export function observeEnvironmentReads(page: Page, baseURL: string) {
  const origin = new URL(baseURL).origin;
  const counts = {
    auth: 0,
    api: 0,
    authNonGet: 0,
    apiNonGet: 0,
    machineResources: 0,
    installedSkills: 0,
  };
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.origin !== origin) return;
    const get = request.method() === 'GET';
    if (url.pathname.startsWith('/auth/')) {
      counts[get ? 'auth' : 'authNonGet'] += 1;
    } else if (url.pathname.startsWith('/api/') || url.pathname === '/openapi.json') {
      counts[get ? 'api' : 'apiNonGet'] += 1;
      if (/^\/api\/v1\/agents\/[^/]+\/resources$/.test(url.pathname)) counts.machineResources += 1;
      if (/^\/api\/v1\/agents\/[^/]+\/skills$/.test(url.pathname)) counts.installedSkills += 1;
    }
  });
  return () => ({ ...counts });
}

const skillNames = ['TypeScript', 'Design systems', 'Release planning'];
export const installedSkills = skillNames.map((name, index) => ({
  id: `fixture-skill-${index}`,
  name,
  version: '1.2',
  source: 'ornn',
  status: 'installed',
}));
export function expectCleanEnvironmentFixture(fixture: LocalStartup) {
  const { writes, unexpected, errors } = fixture;
  expect({ writes, unexpected, errors }).toEqual({ writes: [], unexpected: [], errors: [] });
}

export async function openEnvironment(
  page: Page,
  baseURL: string,
  theme: 'light' | 'dark',
  options?: {
    readonly prepare?: (fixture: LocalStartup) => Promise<void>;
    readonly entry?: 'direct' | 'home';
  },
) {
  await page.addInitScript((appearance) => {
    localStorage.setItem('cma:appearance', appearance);
    const capture = { cls: 0, frames: [] as Frame[], shifts: [] as Shift[] };
    window.environmentCapture = capture;
    new PerformanceObserver((entries) => {
      for (const entry of entries.getEntries() as (PerformanceEntry & {
        value: number;
        hadRecentInput: boolean;
        sources?: {
          node?: Element;
          previousRect?: DOMRectReadOnly;
          currentRect?: DOMRectReadOnly;
        }[];
      })[]) {
        if (!entry.hadRecentInput) capture.cls += entry.value;
        capture.shifts.push({
          ms: entry.startTime,
          value: entry.value,
          recentInput: entry.hadRecentInput,
          sources: (entry.sources ?? []).map(({ node, previousRect, currentRect }) =>
            [
              node?.nodeName ?? '',
              typeof node?.className === 'string' ? node.className : '',
              node?.closest?.('section')?.querySelector('h2')?.textContent ?? '',
              `y=${previousRect?.y ?? 0}→${currentRect?.y ?? 0}`,
            ].join(' '),
          ),
        });
      }
    }).observe({ type: 'layout-shift', buffered: true });
    function rect(element: Element) {
      const { x, y, width, height } = element.getBoundingClientRect();
      return [x, y, width, height];
    }
    function anchors(content: Element | null, labels: readonly string[]) {
      const progress = content?.querySelector(':scope > [aria-label="Sandbox progress"]');
      const nodes = [...(content?.querySelectorAll('h2, button, summary, span') ?? [])];
      return labels.flatMap((label) => {
        const node =
          (label === 'Progress and history' ? progress : null) ??
          nodes.find((candidate) => {
            const text = candidate.textContent?.trim();
            return (
              text === label ||
              (label === 'Skills' &&
                (text === 'No skills installed' || text === 'Installed skills not reported'))
            );
          });
        return node ? [node.getBoundingClientRect().y] : [];
      });
    }
    function sample(ms: number) {
      const tabs = document.querySelector('[aria-label="Environment sections"]');
      const heading = tabs?.closest('section')?.querySelector('h1');
      if (heading && tabs) {
        const selected = tabs.querySelector('[aria-selected="true"]');
        const tab = selected?.textContent;
        const panel = selected?.getAttribute('aria-controls');
        const content = panel ? document.getElementById(panel) : null;
        const dialog = document.querySelector('[role="dialog"][aria-label="Add tools"]');
        const toolDialog = dialog?.querySelectorAll(
          'h2, input:not([type="checkbox"]), .modal__footer button:last-child',
        );
        capture.frames.push({
          ms,
          heading: rect(heading),
          tabs: rect(tabs),
          overview:
            tab === 'Overview'
              ? anchors(content, [
                  'Tasks',
                  'Tools & Skills',
                  'Skills',
                  'Machine details',
                  'Progress and history',
                ])
              : undefined,
          machine:
            tab === 'Machine'
              ? anchors(content, ['Workspaces', 'Resources & runtime', 'Machine details'])
              : undefined,
          tools:
            tab === 'Tools & Skills'
              ? anchors(content, ['Connected tools', 'Add tool', 'Skills by workspace'])
              : undefined,
          toolDialog: toolDialog && [...toolDialog].map((node) => node.getBoundingClientRect().y),
        });
      }
      requestAnimationFrame(sample);
    }
    requestAnimationFrame(sample);
  }, theme);
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL);
  await options?.prepare?.(fixture);
  const direct = options?.entry === 'direct';
  await page.goto(direct ? `/sandboxes/${encodeURIComponent(fixture.sandbox.id)}` : '/');
  if (!direct) {
    await environments(page);
    if (fixture.sandbox.status === 'paused') {
      await page.getByRole('button', { name: 'Expand Paused sandboxes' }).click();
    }
    await resourceRow(page, 'sandbox', fixture.sandbox.id)
      .getByText(fixture.sandbox.name, { exact: true })
      .click();
  }
  await expect(page.getByRole('tablist', { name: 'Environment sections' })).toBeVisible();
  return fixture;
}

export async function pauseEnvironment(page: Page, fixture: LocalStartup) {
  const pausing = recorded<SandboxDetail>('instances.json', 'sandbox-pause');
  const pause = page.getByRole('button', { name: 'Pause', exact: true });
  let submissions = 0;
  await page.route(`**/api/v1/sandboxes/${fixture.sandbox.id}/pause`, async (route) => {
    expect(route.request().method()).toBe('POST');
    expect(Boolean(route.request().headers()['idempotency-key'])).toBe(true);
    submissions += 1;
    fixture.sandbox = {
      ...fixture.sandbox,
      status: 'pausing',
      revision: fixture.sandbox.revision + 1,
      lifecycle: pausing.lifecycle,
    };
    await route.fulfill({ status: 202, json: fixture.sandbox });
  });
  await expect(pause).toBeEnabled();
  await pause.click();
  const confirm = page.getByRole('dialog');
  if (await confirm.isVisible()) await confirm.getByRole('button', { name: /^Pause/ }).click();
  await expect.poll(() => submissions).toBe(1);
  await expect(page.getByRole('region', { name: 'Sandbox progress' })).toBeVisible();
  return () => {
    fixture.sandbox = {
      ...fixture.sandbox,
      status: 'paused',
      revision: fixture.sandbox.revision + 1,
      lifecycle: {
        pause: { allowed: false, reason: 'not_active' },
        revive: { allowed: true },
      },
    };
    expect(submissions).toBe(1);
  };
}

export async function openPausedMachine(page: Page, baseURL: string, theme: 'light' | 'dark') {
  const reading = recorded<AgentResources>('agents.json', 'agent-resources');
  let resourceReads = 0;
  let revives = 0;
  let resourcesAvailable = false;
  const firstRead = deferred<void>();
  const fixture = await openEnvironment(page, baseURL, theme, {
    entry: 'direct',
    prepare: async (local) => {
      const active = local.sandbox;
      local.sandbox = {
        ...active,
        status: 'paused',
        revision: active.revision + 1,
        lifecycle: {
          pause: { allowed: false, reason: 'not_active' },
          revive: { allowed: true },
        },
      };
      await page.route(new URL(`/api/v1/sandboxes/${active.id}/revive`, baseURL).href, (route) => {
        expect(route.request().method()).toBe('POST');
        expect(Boolean(route.request().headers()['idempotency-key'])).toBe(true);
        revives += 1;
        local.sandbox = { ...active, revision: local.sandbox.revision + 1 };
        return route.fulfill({ status: 202, json: local.sandbox });
      });
      await page.route(
        new URL(`/api/v1/agents/${local.agent.id}/resources`, baseURL).href,
        async (route) => {
          expect(route.request().method()).toBe('GET');
          resourceReads += 1;
          await firstRead.promise;
          if (resourcesAvailable) return route.fulfill({ json: reading });
          return route.fulfill({
            status: 503,
            json: { status: 503, code: 'unavailable', detail: 'Usage readings unavailable.' },
          });
        },
      );
    },
  });
  return {
    fixture,
    releaseFirstRead: firstRead.resolve,
    reads: () => resourceReads,
    revives: () => revives,
    recover: () => {
      resourcesAvailable = true;
    },
  };
}

export async function contrastOf(locator: Locator) {
  return locator.evaluate(async (element) => {
    type Rgb = [number, number, number];
    const style = getComputedStyle(element);
    void style.backgroundColor;
    await Promise.allSettled(element.getAnimations().map((animation) => animation.finished));
    const context = document.createElement('canvas').getContext('2d')!;
    const pixel = (color: string): [...Rgb, number] => {
      context.clearRect(0, 0, 1, 1);
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      const { data } = context.getImageData(0, 0, 1, 1);
      return [data[0]!, data[1]!, data[2]!, data[3]!];
    };
    const composite = ([r, g, b, alpha]: [...Rgb, number], [x, y, z]: Rgb): Rgb => {
      const weight = alpha / 255;
      const blend = (foreground: number, background: number) =>
        background + (foreground - background) * weight;
      return [blend(r, x), blend(g, y), blend(b, z)];
    };
    const linear = (channel: number) => {
      const s = channel / 255;
      return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    };
    const luminance = ([r, g, b]: Rgb) =>
      0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    const ratio = (a: Rgb, b: Rgb) => {
      const first = luminance(a);
      const second = luminance(b);
      return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
    };
    const blendBackground = (parent: Element | null): Rgb =>
      parent === null
        ? [255, 255, 255]
        : composite(
            pixel(getComputedStyle(parent).backgroundColor),
            blendBackground(parent.parentElement),
          );
    const adjacent = blendBackground(element.parentElement);
    const opacity = Number(style.opacity) * 255;
    const fullBackground = composite(pixel(style.backgroundColor), adjacent);
    const background = composite([...fullBackground, opacity], adjacent);
    const against = (color: string, base: Rgb, fill = adjacent) =>
      ratio(composite([...composite(pixel(color), fill), opacity], adjacent), base);
    return {
      background,
      text: against(style.color, background, fullBackground),
      restingEdge: against(style.borderBottomColor, adjacent, fullBackground),
      focusVisible: element.matches(':focus-visible'),
      hovered: element.matches(':hover'),
      active: element.matches(':active'),
      outline: {
        width: style.outlineWidth,
        offset: style.outlineOffset,
        contrast: style.outlineStyle === 'none' ? null : against(style.outlineColor, adjacent),
      },
      shadow: style.boxShadow,
      size: element.getBoundingClientRect().height,
    };
  });
}
