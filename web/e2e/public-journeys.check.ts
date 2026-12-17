import { auditSyntheticPublications } from './public-journey-audit.fixture';
import { test, expect, type Page } from '@playwright/test';
import type { TriggerPreview } from '@cma/client';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { publisherFixture } from './public-journeys.fixture';
import { publishCurrentTrigger } from './publisher-current';
import { routePolicy } from './shell-layout.fixture';
import { assertNewAgentCommandSemantics } from './shell-new-agent-a11y.cases';
import { expectFieldError, expectFieldErrorCleared } from './field-error';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const failure of ['missing', 'temporary'] as const) {
      test(`LOCAL public Trigger ${failure} preview at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const boundary = new LocalStartup();
        const preview = {
          ...recorded<TriggerPreview>('triggers.json', 'triggers-preview'),
          always_review: true,
        };
        const missing = failure === 'missing';
        let reads = 0;
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await boundary.route(page, baseURL!);
        // Keep the public visitor anonymous so the auth check does not remount the preview.
        await page.route('**/auth/session', (route) =>
          route.fulfill({ status: 401, json: { authenticated: false } }),
        );
        await page.route('**/api/v1/triggers/public/public_example', (route) => {
          expect(route.request().method()).toBe('GET');
          reads += 1;
          if (!missing && reads > 1) return route.fulfill({ json: preview });
          return route.fulfill({
            status: missing ? 404 : 503,
            contentType: 'application/problem+json',
            json: {
              code: missing ? 'trigger_not_found' : 'trigger_service_unavailable',
              detail: 'Synthetic preview failure.',
            },
          });
        });
        await page.goto('/t/public_example');
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        await expect(page.getByRole('heading', { name: 'Page unavailable' })).toBeVisible();
        await expect(page.getByRole('main').getByRole('alert')).toHaveText(
          missing
            ? 'This page is not available. Ask the publisher for a current link.'
            : 'This page could not be loaded. Try again in a moment.',
        );
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
          width,
        );
        expect(reads).toBe(1);

        const home = page.getByRole('banner').getByRole('link', { name: 'CMA', exact: true });
        await expect(home).toHaveAttribute('href', '/');
        const retry = page.getByRole('button', { name: 'Try again', exact: true });
        if (missing) {
          await expect(retry).toHaveCount(0);
        } else {
          await home.focus();
          await page.keyboard.press('Tab');
          await expect(retry).toBeFocused();
        }
        await page.screenshot({
          path: info.outputPath(`trigger-${failure}-${width}-${theme}.png`),
        });
        if (!missing) {
          await page.keyboard.press('Enter');
          await expect(
            page.getByRole('heading', { name: preview.title, exact: true }),
          ).toBeVisible();
          expect(reads).toBe(2);
        }
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    }
  }
}

test('LOCAL Trigger title error is exposed as an alert and clears after correction', async ({
  page,
  baseURL,
}) => {
  const { harness, boundary } = await publisherFixture(page, baseURL!, 'secondOwner');
  await page.goto('/triggers/manage');
  await page.getByLabel('Model', { exact: true }).fill('fixture-model');
  const next = page.getByRole('button', { name: 'Next', exact: true });
  await next.click();
  await next.click();

  const title = page.getByRole('textbox', { name: 'title', exact: true });
  await expect(title).toHaveValue('');
  await next.click();

  const message = 'Enter a title of 1 to 120 bytes.';
  const error = page.getByRole('alert').filter({ hasText: message });
  await expect(title).toBeFocused();
  await expectFieldError(title, message);
  await expect(error).toMatchAriaSnapshot(`- alert: ${message}`);

  await page.keyboard.type('Project notes');
  await expect(title).toHaveValue('Project notes');
  await expectFieldErrorCleared(title);
  await expect(title).toHaveAccessibleDescription('');
  await expect(error).toHaveCount(0);
  expect(harness.commands).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

async function expectTheme(page: Page, theme: 'light' | 'dark') {
  await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
}

async function exposeNavigation(page: Page) {
  const navigation = page.getByRole('complementary', { name: 'Application navigation' });
  if (page.viewportSize()!.width === 390 && !(await navigation.isVisible())) {
    await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
    await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toBeVisible();
  }
}

for (const width of [390, 1600] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.use({
        viewport: { width, height: width === 390 ? 844 : 1000 },
        colorScheme: theme,
      });
      test.beforeEach(async ({ page }) => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('LOCAL ordinary user on /triggers/manage sees Publishing unavailable without Tasks selected', async ({
        page,
        baseURL,
        browserName,
      }, info) => {
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await page.goto('/triggers/manage');

        const nav = page.getByRole('complementary', { name: 'Application navigation' });
        const mode = nav.getByRole('group', { name: 'Navigation view' });
        const tasks = mode.getByRole('button', { name: 'Tasks', exact: true });
        const environments = mode.getByRole('button', { name: 'Environments', exact: true });
        const expectUnavailableState = async () => {
          await expect(page).toHaveURL(`${baseURL}/triggers/manage`);
          await expect(
            page.getByRole('heading', { level: 1, name: 'Publishing unavailable', exact: true }),
          ).toBeVisible();
          await expectTheme(page, theme);
          await exposeNavigation(page);
          await expect(tasks).toHaveAttribute('aria-pressed', 'false');
          await expect(environments).toHaveAttribute('aria-pressed', 'false');
          await expect(nav.getByRole('link', { name: 'Triggers', exact: true })).toHaveCount(0);
          await expect(
            nav.getByRole('button', { name: 'New agent', exact: true }),
          ).not.toHaveAttribute('aria-current', /.+/);
          if (browserName === 'chromium') {
            const cdp = await page.context().newCDPSession(page);
            try {
              const { nodes } = (await cdp.send('Accessibility.getFullAXTree')) as {
                nodes: {
                  role?: { value?: string };
                  name?: { value?: string };
                  properties?: { name: string; value?: { value?: unknown } }[];
                }[];
              };
              const tasksNode = nodes.find(
                (node) => node.role?.value === 'button' && node.name?.value === 'Tasks',
              );
              const environmentsNode = nodes.find(
                (node) => node.role?.value === 'button' && node.name?.value === 'Environments',
              );
              expect(
                tasksNode?.properties?.find((prop) => prop.name === 'pressed')?.value?.value,
              ).toBe('false');
              expect(
                environmentsNode?.properties?.find((prop) => prop.name === 'pressed')?.value?.value,
              ).toBe('false');
            } finally {
              await cdp.detach();
            }
          }
        };

        await expectUnavailableState();
        await page.reload();
        await expectUnavailableState();

        await page.screenshot({ path: info.outputPath('publishing-unavailable-navigation.png') });
        await environments.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(tasks).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(page).toHaveURL(`${baseURL}/agent-manager`);
        await exposeNavigation(page);
        await expect(tasks).toHaveAttribute('aria-pressed', 'true');
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });

      test('LOCAL Trigger publishing wizard exposes the current step in DOM and accessibility tree', async ({
        page,
        baseURL,
        browserName,
      }, info) => {
        const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
        await page.goto('/triggers/manage');

        if (width === 390) {
          const banner = page.getByRole('banner');
          await expect(banner).toContainText('Agent Manager');
          await expect(banner.getByRole('button', { name: 'Show navigation' })).toBeVisible();
        }

        const nav = page.getByRole('complementary', { name: 'Application navigation' });
        const mode = nav.getByRole('group', { name: 'Navigation view' });
        const tasks = mode.getByRole('button', { name: 'Tasks', exact: true });
        const environments = mode.getByRole('button', { name: 'Environments', exact: true });
        const steps = page.getByRole('list', { name: 'Publishing steps', exact: true });
        const items = steps.getByRole('listitem');
        const next = page.getByRole('button', { name: 'Next', exact: true });
        const back = page.getByRole('button', { name: 'Back', exact: true });
        const stepNames = [
          'What it opens',
          'When someone clicks again',
          'What it says',
          'Where it lives',
          'Publish',
        ] as const;

        const expectWizardStep = async (activeIndex: number) => {
          const heading = page.getByRole('heading', {
            level: 2,
            name: stepNames[activeIndex],
            exact: true,
          });
          await expect(heading).toBeFocused();
          await expect(items).toHaveCount(stepNames.length);
          await expect(steps.locator('li[aria-current="step"]')).toHaveCount(1);
          for (let index = 0; index < stepNames.length; index += 1) {
            const item = items.nth(index);
            if (index === activeIndex) {
              await expect(item).toHaveAttribute('aria-current', 'step');
            } else {
              await expect(item).not.toHaveAttribute('aria-current', /.+/);
            }
          }
          const activeBorder = await items
            .nth(activeIndex)
            .locator('.trigger-steps__number')
            .evaluate((node) => getComputedStyle(node).borderBottomColor);
          const inactiveBorder = await items
            .nth(activeIndex === 0 ? 1 : 0)
            .locator('.trigger-steps__number')
            .evaluate((node) => getComputedStyle(node).borderBottomColor);
          expect(activeBorder).not.toBe(inactiveBorder);
          const expectedSnapshot = stepNames
            .map(
              (name, index) =>
                `  - listitem: ${String(index + 1)} ${name}${index === activeIndex ? ' (current step)' : ''}`,
            )
            .join('\n');
          await expect(steps).toMatchAriaSnapshot(
            `- list "Publishing steps":\n${expectedSnapshot}`,
          );
          if (browserName === 'chromium') {
            const cdp = await page.context().newCDPSession(page);
            try {
              const { nodes } = (await cdp.send('Accessibility.getFullAXTree')) as {
                nodes: {
                  nodeId: string;
                  role?: { value?: string };
                  name?: { value?: string };
                  childIds?: string[];
                }[];
              };
              const byId = new Map(nodes.map((node) => [node.nodeId, node]));
              const listNode = nodes.find(
                (node) => node.role?.value === 'list' && node.name?.value === 'Publishing steps',
              );
              expect(listNode).toBeDefined();
              const collectText = (nodeId: string): string[] => {
                const node = byId.get(nodeId);
                if (!node) return [];
                if (node.role?.value === 'StaticText')
                  return node.name?.value ? [node.name.value] : [];
                return (node.childIds ?? []).flatMap(collectText);
              };
              const listItems = (listNode?.childIds ?? [])
                .map((id) => byId.get(id))
                .filter((node) => node?.role?.value === 'listitem');
              expect(listItems).toHaveLength(stepNames.length);
              listItems.forEach((node, index) => {
                const text = collectText(node!.nodeId).join(' ');
                if (index === activeIndex) {
                  expect(text).toBe(`${String(index + 1)} ${stepNames[index]} (current step)`);
                } else {
                  expect(text).toBe(`${String(index + 1)} ${stepNames[index]}`);
                }
              });
            } finally {
              await cdp.detach();
            }
          }
        };

        await expectWizardStep(0);
        await expectTheme(page, theme);
        await exposeNavigation(page);
        await expect(nav.getByRole('link', { name: 'Triggers', exact: true })).toHaveAttribute(
          'aria-current',
          'page',
        );
        await expect(tasks).toHaveAttribute('aria-pressed', 'false');
        await expect(environments).toHaveAttribute('aria-pressed', 'false');
        await page.reload();
        await expectWizardStep(0);

        await page.getByLabel('Model', { exact: true }).fill('fixture-model');
        const saveDraft = page.getByRole('button', { name: 'Save draft', exact: true });
        const forward = async (activeIndex: number) => {
          await saveDraft.focus();
          await page.keyboard.press('Tab');
          await expect(next).toBeFocused();
          await page.keyboard.press('Enter');
          await expectWizardStep(activeIndex);
        };
        await forward(1);
        await page.screenshot({ path: info.outputPath('publishing-wizard-current-step.png') });
        await forward(2);
        await page.getByRole('textbox', { name: 'title', exact: true }).fill('Project notes');
        await forward(3);
        await forward(4);

        await saveDraft.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(back).toBeFocused();
        await page.keyboard.press('Enter');
        await expectWizardStep(3);

        expect(harness.commands).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });

      test('LOCAL New agent exposes a keyboard command without a current-page state', async ({
        page,
        baseURL,
        browserName,
      }, info) => {
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await routePolicy(page);
        await page.goto('/agent-manager');
        await expect(page.getByRole('textbox', { name: 'Your task', exact: true })).toBeVisible();
        await expectTheme(page, theme);
        await exposeNavigation(page);
        await assertNewAgentCommandSemantics(page, browserName === 'chromium');
        await page.screenshot({ path: info.outputPath('new-agent-navigation.png') });

        await page.goto('/triggers/manage');
        await expect(
          page.getByRole('heading', { level: 1, name: 'Publishing unavailable', exact: true }),
        ).toBeVisible();
        await exposeNavigation(page);
        const nav = page.getByRole('complementary', { name: 'Application navigation' });
        await nav.getByRole('button', { name: 'Search', exact: true }).focus();
        await page.keyboard.press('Shift+Tab');
        const newAgent = nav.getByRole('button', { name: 'New agent', exact: true });
        await expect(newAgent).toBeFocused();
        await expect(newAgent).not.toHaveAttribute('aria-current');
        await page.keyboard.press('Enter');
        await expect(page).toHaveURL(new URL('/agent-manager', baseURL).href);
        await exposeNavigation(page);
        await assertNewAgentCommandSemantics(page, browserName === 'chromium');
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    });
  }
}

for (const role of ['owner', 'secondOwner'] as const) {
  test(`LOCAL current publisher driver publishes pinned inline configuration for ${role}`, async ({
    page,
    baseURL,
  }) => {
    const { harness, boundary } = await publisherFixture(page, baseURL!, role);
    const result = await publishCurrentTrigger(harness, page, role);
    expect(result.revision.content.target.inline).toEqual(result.target);
    expect(result.target.image).toBeUndefined();
    expect(result.revision.content.target.agent_profile.id).toBe(`generated-agent-${role}`);
    expect(result.document.draft.target).toEqual(result.revision.content.target);
    expect(result.target.workspace?.repository?.ref).toBe('b'.repeat(40));
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}

import { taskFixture } from './public-task.fixture';
import {
  createContextualTask,
  openWorkspacesTab,
  workspaceAgentButton,
} from './lifecycle-creation';
import { assertContextualTask } from './public-journey-contracts';

test('LOCAL current contextual task driver resolves the operation and verifies the first answer', async ({
  page,
  baseURL,
}) => {
  const { harness, boundary, workspace, message } = await taskFixture(page, baseURL!);
  await page.goto(`/sandboxes/${boundary.sandbox.id}`);
  const created = await createContextualTask(page, harness, workspace, message);
  expect(created.agent.id).toBe(boundary.agent.id);
  expect(created.operationId).toBe('inline-operation');
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL contextual task recovery keeps the exact request and key after response loss', async ({
  page,
  baseURL,
}) => {
  const { harness, boundary, workspace, message, bodies } = await taskFixture(page, baseURL!, true);
  await page.goto(`/sandboxes/${boundary.sandbox.id}`);
  await openWorkspacesTab(page);
  await workspaceAgentButton(page, workspace).click();
  const dialog = page.getByRole('dialog', { name: 'New task', exact: true });
  await dialog.getByRole('textbox', { name: 'Your task', exact: true }).fill(message);
  await dialog.getByRole('button', { name: 'Start task', exact: true }).click();
  await dialog.getByRole('button', { name: 'Recover original task', exact: true }).click();
  await page.waitForURL(`/agents/${boundary.agent.id}`);
  expect(bodies).toHaveLength(2);
  assertContextualTask(bodies[0], workspace.id, message);
  expect(bodies[1]).toEqual(bodies[0]);
  expect(harness.commands[0]?.key).toBeTruthy();
  expect(harness.commands[1]).toEqual(harness.commands[0]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL compiled publications produce evidence accepted by the final auditor', async ({
  browser,
  baseURL,
}) => {
  const publications = [];
  for (const role of ['owner', 'secondOwner'] as const) {
    const page = await browser.newPage();
    try {
      const { harness, boundary } = await publisherFixture(page, baseURL!, role);
      publications.push(await publishCurrentTrigger(harness, page, role));
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    } finally {
      await page.close();
    }
  }
  auditSyntheticPublications(publications);
});
