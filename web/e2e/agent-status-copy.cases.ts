import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { insideViewport, routeHead, routePolicy } from './shell-layout.fixture';

async function openNavigation(page: Page, width: number) {
  if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
  return page.getByRole('tree', { name: 'Personal Agents' });
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`Agent status copy at ${width}px in ${theme}`, () => {
      test.beforeEach(async ({ page }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('stopped setup keeps an editable draft after leaving and returning', async ({
        page,
        baseURL,
      }) => {
        const boundary = new LocalStartup();
        const next = {
          ...boundary.agent,
          id: 'agt_next',
          title: 'Another task',
          worktree: { ...boundary.agent.worktree, id: 'wkt_next' },
        };
        boundary.otherAgents = [next];
        boundary.agent = {
          ...boundary.agent,
          title: 'Failed task',
          status: 'failed',
          ready_at: undefined,
          first_message: { state: 'queued', purpose: 'task', queued_at: localTime },
          failure: {
            class: 'terminal',
            detail: 'The worktree could not be created.',
            remediation: 'Review the selected profile before trying again.',
          },
          worktree: { ...boundary.agent.worktree, status: 'failed' },
        };
        const row = boundary.workspace.agents[0]!;
        boundary.workspace = {
          ...boundary.workspace,
          agents: [
            { ...row, title: boundary.agent.title, status: 'failed' },
            { ...row, id: next.id, title: next.title, worktree_id: next.worktree.id },
          ],
        };
        await boundary.route(page, baseURL!);
        await routePolicy(page);
        await page.goto('/agents/agt_contract');
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const setup = page.getByRole('region', { name: 'Task preparation' });
        const field = setup.getByRole('textbox', { name: 'Follow-up message' });
        const expectStopped = async () => {
          await expect(setup.getByRole('heading', { name: 'Setup needs attention' })).toBeVisible();
          await expect(setup.getByText('Task hasn’t started', { exact: true })).toBeVisible();
          await expect(field).toHaveAccessibleDescription(/Setup stopped\. Sending is unavailable/);
          await expect(field).toHaveAttribute('placeholder', 'Keep or copy your draft');
          await expect(setup.getByRole('button', { name: 'Send', exact: true })).toBeDisabled();
        };
        await expectStopped();
        const progress = setup.getByRole('region', { name: 'Recorded setup progress' });
        await expect(
          progress.getByRole('listitem').filter({ hasText: 'Creating worktree' }),
        ).toContainText('Needs attention');
        await expect(setup.getByText(/Review the selected profile/)).toBeVisible();
        await field.fill('Retain this draft after setup stops');
        await field.press('Control+Enter');
        await expect(field).toBeFocused();
        await field.scrollIntoViewIfNeeded();
        await expect(field).toBeInViewport();
        await (
          await openNavigation(page, width)
        )
          .getByRole('link', { name: /Another task/ })
          .click();
        await expect(page).toHaveURL(/\/agents\/agt_next$/);
        await (
          await openNavigation(page, width)
        )
          .getByRole('link', { name: /Failed task/ })
          .click();
        await expectStopped();
        await expect(field).toHaveValue('Retain this draft after setup stops');
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });

      test('pause status agrees across surfaces and the running composer keeps a draft', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        const { boundary } = fixture;
        fixture.queued.enabled = true;
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        const updateSandbox = (status: 'pausing' | 'paused') => {
          boundary.sandbox = {
            ...boundary.sandbox,
            status,
            lifecycle: {
              pause: { allowed: false, reason: 'not_active' },
              revive: { allowed: status === 'paused' },
              operation:
                status === 'pausing'
                  ? { purpose: 'pause', phase: 'teardown_runtime', started_at: localTime }
                  : undefined,
            },
          };
          boundary.agent = { ...boundary.agent, sandbox: { ...boundary.agent.sandbox, status } };
        };
        try {
          await fixture.route(page, baseURL!);
          await routeHead(page, fixture);
          await page.route('**/api/v1/resource-access/workspace/wks_route', (route) =>
            route.fulfill({
              json: {
                capabilities: ['view_details'],
                owner: { kind: 'person', is_current_person: true },
                revalidate_at: null,
                policy_revision: 1,
              },
            }),
          );
          await page.clock.install();
          await page.goto('/agents/agt_contract');
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          const field = page.getByRole('textbox', { name: 'Message', exact: true });
          const queue = page.getByRole('button', { name: 'Queue message', exact: true });
          await expect(field).toHaveAttribute('placeholder', /follow-up.*queued/);
          await field.fill('Draft during pause');
          await expect(queue).toBeEnabled();
          updateSandbox('pausing');
          const nextSandbox = page.waitForResponse(
            (response) =>
              new URL(response.url()).pathname === '/api/v1/sandboxes/sbx_route' &&
              response.request().method() === 'GET' &&
              response.ok(),
          );
          await page.clock.runFor(61_000);
          expect(await (await nextSandbox).json()).toMatchObject({ status: 'pausing' });
          await expect(queue).toBeDisabled({ timeout: 15_000 });
          await expect(field).toHaveAccessibleDescription(
            /Messages cannot be sent while the Sandbox is changing state/,
          );
          await field.press('Enter');
          await expect(field).toHaveValue('Draft during pause');
          await expect(field).toBeFocused();
          await field.clear();
          await expect(field).toHaveAttribute(
            'placeholder',
            'Keep a draft until sending is available',
          );
          await expect(field).toBeFocused();
          await insideViewport(field);

          for (const [status, label] of [
            ['pausing', 'Pausing'],
            ['paused', 'Paused'],
          ] as const) {
            updateSandbox(status);
            await page.goto('/workspaces/wks_route');
            const route = '/agents/agt_contract';
            const row = page
              .getByRole('region', { name: 'Agent list' })
              .getByRole('row')
              .filter({ has: page.locator(`a[href="${route}"]`) });
            const statusCell = row.getByRole('cell', { name: label, exact: true });
            await expect(statusCell).toBeVisible();
            const agentLink = (await openNavigation(page, width)).locator(`a[href="${route}"]`);
            await expect(agentLink).toHaveAccessibleName(new RegExp(`, ${label},`));
            await agentLink.click();
            const header = page.locator('header.agent-toolbar');
            await expect(header.getByText(label, { exact: true })).toBeVisible();
            await page.reload();
            await expect(header.getByText(label, { exact: true })).toBeVisible();
            const selected = (await openNavigation(page, width)).locator(`a[href="${route}"]`);
            await expect(selected).toHaveAttribute('aria-current', 'page');
            await expect(selected).toHaveAccessibleName(new RegExp(`, ${label},`));
          }
          expect(fixture.writes).toEqual([]);
          expect(boundary.writes).toEqual([]);
          expect(boundary.unexpected).toEqual([]);
          expect(boundary.errors).toEqual([]);
          expect(fixture.errors).toEqual([]);
        } catch (error) {
          await info.attach('Agent status at failure', {
            body: await page.locator('body').ariaSnapshot(),
            contentType: 'text/plain',
          });
          throw error;
        } finally {
          await fixture.close(page);
        }
      });
    });
  }
}
