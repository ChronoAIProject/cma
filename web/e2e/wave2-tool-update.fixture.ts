import { expect, type Page } from '@playwright/test';
import { REQUIRED_AGENT_SCOPES } from '../src/agent/requiredScopes';
import { deferred } from '../src/data/testing/deferred.test-support';
import {
  contrastOf,
  expectCleanEnvironmentFixture,
  expectStableAnchors,
  installedSkills,
  observeEnvironmentReads,
  openEnvironment,
  saveLayout,
  writeEnvironmentEvidence,
} from './wave2-environment.fixture';

export async function recordToolUpdate(
  page: Page,
  baseURL: string,
  theme: 'light' | 'dark',
  width: number,
  outputPath: (filename: string) => string,
) {
  const baseline = [...REQUIRED_AGENT_SCOPES].sort();
  const services = [...baseline, 'api-github', 'storage'];
  const readCounts = observeEnvironmentReads(page, baseURL);
  let submissions = 0;
  let originalIdentity: string | undefined;
  const catalogue = deferred<void>();
  const firstSubmission = deferred<void>();
  const fixture = await openEnvironment(page, baseURL, theme, {
    entry: 'direct',
    prepare: async (local) => {
      local.agent = { ...local.agent, reach: baseline };
      local.sandbox = { ...local.sandbox, nyxid_services: baseline };
      await page.route(`**/api/v1/agents/${local.agent.id}/skills`, (route) =>
        route.fulfill({ json: { items: installedSkills, pending: false, can_install: true } }),
      );
      await page.route('**/api/v1/profile-authoring/services', async (route) => {
        await catalogue.promise;
        await route.fulfill({
          json: [
            { id: 'api-github', name: 'GitHub' },
            { id: 'storage', name: 'Storage' },
          ],
        });
      });
      await page.route(
        `**/api/agent-manager/v1/agents/${local.agent.id}/service-access`,
        async (route) => {
          const request = route.request();
          expect(request.method()).toBe('PUT');
          expect(request.postDataJSON()).toEqual({ services, expected_services: baseline });
          const identity = request.headers()['idempotency-key'];
          expect(Boolean(identity)).toBe(true);
          submissions += 1;
          if (submissions === 1) {
            originalIdentity = identity;
            await firstSubmission.promise;
            await route.fulfill({ status: 503, json: { detail: 'RAW_ERROR_SENTINEL' } });
            return;
          }
          expect(identity, 'retry retained the original command identity').toBe(originalIdentity);
          local.agent = { ...local.agent, reach: services };
          local.sandbox = {
            ...local.sandbox,
            nyxid_services: services,
            revision: local.sandbox.revision + 1,
          };
          await route.fulfill({
            json: {
              id: 'local-optional-tools-update',
              agent_id: local.agent.id,
              status: 'succeeded',
              services,
              reason: 'Owner updated tool access.',
            },
          });
        },
      );
    },
  });
  const stem = `2b-environment-tools-retry-${width}-${theme}`;
  const still = (state: string) => page.screenshot({ path: outputPath(`${stem}-${state}.png`) });
  const overview = page.getByRole('tabpanel', { name: 'Overview' });
  await expect(overview.getByText('No connected tools', { exact: true })).toBeVisible();
  await expect(overview.getByText(installedSkills[0]!.name, { exact: true })).toBeVisible();
  await overview.getByRole('button', { name: 'Add tool' }).click();
  const tools = page.getByRole('tabpanel', { name: 'Tools & Skills' });
  await expect(page.getByText('Loading services', { exact: true })).toBeVisible();
  await still('loading');
  const firstDialogFrame = await page.evaluate(() => window.environmentCapture.frames.length);
  const dialog = page.getByRole('dialog', { name: 'Add tools' });
  const position = () =>
    page.evaluate(async () => {
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
      return window.environmentCapture.frames.at(-1)?.toolDialog ?? [];
    });
  const before = await position();
  expect(before).toHaveLength(3);
  const remainsSteady = async () => expectStableAnchors('Add tools', before, await position());
  catalogue.resolve();
  const search = page.getByRole('textbox', { name: 'Find a tool' });
  await expect(dialog.getByRole('checkbox')).toHaveCount(2);
  await remainsSteady();
  await search.fill('missing service');
  await expect(dialog.getByRole('checkbox')).toHaveCount(0);
  await remainsSteady();
  await search.fill('GitHub');
  await expect(dialog.getByRole('checkbox')).toHaveCount(1);
  await dialog.getByRole('checkbox', { name: 'GitHub' }).check();
  await search.clear();
  await dialog.getByRole('checkbox', { name: 'Storage' }).check();
  await page.getByRole('button', { name: 'Save tools' }).click();
  try {
    const saving = dialog.getByRole('button', { name: 'Saving tools…' });
    await expect(saving).toBeDisabled();
    const contrast = await contrastOf(saving);
    await writeEnvironmentEvidence(outputPath('saving-contrast.json'), contrast);
    expect(contrast.text).toBeGreaterThanOrEqual(4.5);
    await still('saving');
  } finally {
    firstSubmission.resolve();
  }
  const retry = page.getByRole('button', { name: 'Retry tool update' });
  await expect(dialog.getByRole('alert')).toContainText(
    'We couldn’t confirm the tool access change',
  );
  expect(await page.getByText('RAW_ERROR_SENTINEL', { exact: true }).count()).toBe(0);
  await remainsSteady();
  await still('unconfirmed');
  const lastDialogFrame = await page.evaluate(() => window.environmentCapture.frames.length);
  await retry.click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('list', { name: 'Current notifications' })).toContainText(
    'Tool access updated.',
  );
  const connected = tools.getByRole('list', { name: 'Connected tools' });
  await expect(connected.getByRole('listitem')).toHaveCount(2);
  await still('confirmed');
  await expect(tools.getByRole('button', { name: 'Add tool' })).toBeFocused();
  expect(submissions).toBe(2);
  expect(readCounts().machineResources).toBe(0);
  const capture = await saveLayout(page, outputPath(`${stem}.json`));
  expect(capture.cls, 'tool update CLS').toBeLessThanOrEqual(0.01);
  const sections = capture.frames[firstDialogFrame]?.tools ?? [];
  expect(sections).toHaveLength(3);
  for (const frame of capture.frames.slice(firstDialogFrame))
    expectStableAnchors('Tools & Skills', sections, frame.tools);
  for (const frame of capture.frames.slice(firstDialogFrame, lastDialogFrame))
    expectStableAnchors('Add tools', before, frame.toolDialog);
  await writeEnvironmentEvidence(outputPath('reads.json'), readCounts());
  expectCleanEnvironmentFixture(fixture);
}
