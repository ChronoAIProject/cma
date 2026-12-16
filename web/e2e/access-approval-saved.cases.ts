import { expect, test } from '@playwright/test';
import { LocalStartup, localTime, routeAccessRequestCatalog } from './agent-startup-fixtures';

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL saved access approval through Resume at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const originalReach = ['chrono-llm-public', 'ornn-api'];
      boundary.sandbox = {
        ...boundary.sandbox,
        status: 'paused',
        lifecycle: { pause: { allowed: false }, revive: { allowed: true } },
      };
      boundary.agent = {
        ...boundary.agent,
        reach: originalReach,
        status: 'paused',
        sandbox: { ...boundary.agent.sandbox, status: 'paused' },
      };
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await routeAccessRequestCatalog(page);
      let status: 'pending' | 'connecting' | 'applying' | 'succeeded' | 'failed' = 'pending';
      let approvals = 0;
      let resumes = 0;
      let connectionReady = false;
      const connection = { target: { type: 'agent_access_request', id: 'access-browser' } };
      let enableResume = () => {};
      const resumeReleased = new Promise<void>((resolve) => {
        enableResume = resolve;
      });
      const request = () => ({
        id: 'access-browser',
        agent_id: boundary.agent.id,
        status,
        services: ['api-github'],
        reason: 'Synthetic request explanation.',
        ...(status === 'connecting' ? { connection } : {}),
        ...(status === 'failed' ? { error: 'access_update_cannot_continue' } : {}),
      });
      await page.route('**/api/agent-manager/v1/agents/agt_contract/access-requests', (route) =>
        route.fulfill({ json: { items: [request()] } }),
      );
      await page.route('**/access-requests/access-browser/approve', (route) => {
        approvals++;
        expect(route.request().postDataJSON().services).toEqual([...originalReach, 'api-github']);
        status = 'connecting';
        return route.fulfill({ json: request() });
      });
      await page.route('**/auth/connections/check', (route) => {
        const requestCheck = route.request().postDataJSON().target.type === connection.target.type;
        const ready = !requestCheck || connectionReady;
        return route.fulfill({
          json: {
            owner: 'local-owner',
            ready,
            checked_at: localTime,
            services: ready
              ? []
              : [
                  {
                    service: 'api-github',
                    display_name: 'GitHub',
                    kind: 'nyxid',
                    state: 'inactive',
                    connection_mode: 'hosted',
                  },
                ],
          },
        });
      });
      await page.route('**/api/v1/sandboxes/sbx_route/revive', async (route) => {
        resumes++;
        expect(route.request().method()).toBe('POST');
        expect(route.request().headers()['idempotency-key']).toBeTruthy();
        await resumeReleased;
        boundary.sandbox = {
          ...boundary.sandbox,
          revision: boundary.sandbox.revision + 1,
          status: 'active',
          lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
        };
        boundary.agent = {
          ...boundary.agent,
          sandbox: { ...boundary.agent.sandbox, status: 'active' },
        };
        await route.fulfill({ json: boundary.sandbox, status: 202 });
      });
      const capture = (state: string) =>
        page.screenshot({
          path: info.outputPath(`${state}-${width}-${theme}.png`),
          animations: 'disabled',
        });
      await page.goto('/agents/agt_contract');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const approve = page.getByRole('button', { name: 'Approve', exact: true });
      await expect(approve).toBeEnabled();
      await approve.click();
      const wizard = page.getByRole('dialog', { name: 'Connect Agent services' });
      await expect(wizard.getByText('Connection needed')).toBeVisible();
      await wizard.getByRole('button', { name: 'Cancel', exact: true }).click();
      const connect = page.getByRole('button', { name: 'Connect services', exact: true });
      await expect(connect).toBeVisible();
      await capture('reopen-connection');
      await connect.click();
      await expect(wizard.getByText('Connection needed')).toBeVisible();
      await expect(approve).toHaveCount(0);
      connectionReady = true;
      const paused = page.getByRole('dialog', { name: 'Approval saved' });
      await expect(paused.getByRole('heading')).toBeFocused();
      await expect(paused.getByText('Resume the Sandbox to apply access.')).toBeVisible();
      await expect(
        paused.getByRole('list', { name: 'Services approved in this request' }),
      ).toHaveText('GitHub');
      await expect(paused.getByRole('button', { name: 'Already granted (2)' })).toBeVisible();
      await expect(paused).not.toContainText(
        /api-github|Agent key|Approving updates|Synthetic request explanation/,
      );
      const resume = paused.getByRole('button', { name: 'Resume', exact: true });
      await expect(resume).toBeEnabled();
      expect((await paused.boundingBox())?.width).toBe(width === 1440 ? 700 : 358);
      expect((await resume.boundingBox())?.height).toBe(width === 1440 ? 40 : 44);
      await capture('paused');

      await resume.click();
      const resuming = paused.getByRole('button', { name: 'Resuming…' });
      await expect(resuming).toBeDisabled();
      await expect.poll(() => resumes).toBe(1);
      await resuming.click({ force: true });
      enableResume();
      const applying = page.getByRole('dialog', { name: 'Applying access' });
      await expect(applying.getByText('GitHub', { exact: true })).toBeVisible();
      await expect(applying.getByRole('heading')).toBeFocused();
      await capture('applying');
      expect(resumes).toBe(1);
      expect(approvals).toBe(1);

      await page.reload();
      await expect(
        applying.getByText('Service details unavailable.', { exact: true }),
      ).toBeVisible();
      await expect(applying.getByText('GitHub', { exact: true })).toHaveCount(0);
      status = 'succeeded';
      await expect(applying).toHaveCount(0);
      await expect(
        page.getByText('Access ready. Your Agent was notified.', { exact: true }),
      ).toHaveCount(0);
      await capture('applied');

      status = 'applying';
      await page.reload();
      await expect(applying).toBeVisible();
      status = 'failed';
      const failed = page.getByRole('dialog', { name: 'Access update failed' });
      await expect(failed.getByRole('heading')).toBeFocused();
      await expect(failed.getByText('Ask your Agent for a new access request.')).toBeVisible();
      await expect(failed).not.toContainText('access_update_cannot_continue');
      await capture('failed');
      await failed
        .getByRole('button', { name: 'Dismiss', exact: true })
        .filter({ hasText: 'Dismiss' })
        .click();
      await expect(failed).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Review access request' })).toHaveCount(0);
      expect(approvals).toBe(1);
      expect(resumes).toBe(1);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
