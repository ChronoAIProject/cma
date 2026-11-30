import { auditSyntheticPublications } from './public-journey-audit.fixture';
import { test, expect } from '@playwright/test';
import type { TriggerPreview } from '@cma/client';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { publisherFixture } from './public-journeys.fixture';
import { publishCurrentTrigger } from './publisher-current';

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
        await expect(page.getByRole('alert')).toHaveText(
          missing
            ? 'This page is not available. Ask the publisher for a current link.'
            : 'This page could not be loaded. Try again in a moment.',
        );
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
          width,
        );
        expect(reads).toBe(1);

        const retry = page.getByRole('button', { name: 'Try again', exact: true });
        if (missing) {
          await expect(retry).toHaveCount(0);
        } else {
          await page.getByRole('link', { name: 'CMA', exact: true }).focus();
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
  await expect(title).toHaveAttribute('aria-invalid', 'true');
  await expect(title).toHaveAccessibleDescription(message);
  await expect(error).toMatchAriaSnapshot(`- alert: ${message}`);

  await page.keyboard.type('Project notes');
  await expect(title).toHaveValue('Project notes');
  await expect(title).toHaveAttribute('aria-invalid', 'false');
  await expect(title).toHaveAccessibleDescription('');
  await expect(error).toHaveCount(0);
  expect(harness.commands).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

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
