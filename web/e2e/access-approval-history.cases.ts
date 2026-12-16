import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, localTime, routeAccessRequestCatalog } from './agent-startup-fixtures';

async function appearance(page: Page, theme: 'light' | 'dark') {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}

const requests = '**/api/agent-manager/v1/agents/agt_contract/access-requests';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL running approval can close while access is applied in ${theme}`, async ({
    page,
    baseURL,
  }, info) => {
    await appearance(page, theme);
    const boundary = new LocalStartup();
    const reach = ['chrono-llm-public', 'ornn-api'];
    boundary.agent = {
      ...boundary.agent,
      status: 'ready',
      reach,
      sandbox: { ...boundary.agent.sandbox, status: 'active' },
    };
    boundary.sandbox = {
      ...boundary.sandbox,
      status: 'active',
      lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
    };
    await boundary.route(page, baseURL!);
    await routeAccessRequestCatalog(page);
    let status = 'pending';
    let approvals = 0;
    let releaseApproval = () => {};
    const approvalReceipt = new Promise<void>((resolve) => {
      releaseApproval = resolve;
    });
    const request = () => ({
      id: 'access-browser',
      agent_id: boundary.agent.id,
      status,
      services: ['api-github'],
      reason: 'Synthetic request.',
    });
    await page.route(requests, (route) => route.fulfill({ json: { items: [request()] } }));
    await page.route(`${requests}/access-browser/approve`, async (route) => {
      approvals++;
      expect(route.request().postDataJSON().services).toEqual([...reach, 'api-github']);
      await approvalReceipt;
      status = 'applying';
      boundary.sandbox = {
        ...boundary.sandbox,
        revision: boundary.sandbox.revision + 1,
        lifecycle: {
          pause: { allowed: false, reason: 'work_in_progress' },
          revive: { allowed: false },
        },
      };
      await route.fulfill({ json: request() });
    });
    await page.goto('/agents/agt_contract');
    const review = page.getByRole('dialog', { name: 'Allow service access?' });
    await review.getByRole('button', { name: 'Approve', exact: true }).click();
    await expect.poll(() => approvals).toBe(1);
    await expect(review.getByText('Saving approval…')).toBeVisible();
    await review.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(review).toHaveCount(0);
    const reviewEntry = page.getByRole('button', { name: 'Review access request', exact: true });
    const header = page.locator('[data-agent-toolbar]');
    const composer = page.getByRole('textbox', { name: 'Message', exact: true });
    const progressBanner = (status: string) =>
      page.locator('.message-stream').getByText(status, { exact: true });
    try {
      await expect(reviewEntry).toHaveCount(0);
      await expect(header.getByText('Saving approval…', { exact: true })).toBeVisible();
      await expect(composer).toHaveAccessibleDescription(/Saving approval…/);
      await expect(progressBanner('Saving approval…')).toBeVisible();
    } finally {
      releaseApproval();
    }
    await expect(header.getByText('Applying access', { exact: true })).toBeVisible();
    await expect(composer).toHaveAccessibleDescription(/Applying access/);
    await expect(progressBanner('Applying access')).toBeVisible();
    await expect(page.getByText('Sandbox work is in progress.', { exact: false })).toHaveCount(0);
    await expect(reviewEntry).toHaveCount(0);
    await page.screenshot({
      path: info.outputPath(`applying-access-1440-${theme}.png`),
      animations: 'disabled',
    });
    status = 'succeeded';
    boundary.agent = { ...boundary.agent, reach: [...reach, 'api-github'] };
    boundary.sandbox = {
      ...boundary.sandbox,
      revision: boundary.sandbox.revision + 1,
      lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
    };
    await expect(
      page.getByText('Access ready. Your Agent was notified.', { exact: true }),
    ).toHaveCount(1);
    await expect(reviewEntry).toHaveCount(0);
    await expect(header.getByText('Applying access', { exact: true })).toHaveCount(0);
    expect(approvals).toBe(1);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });

  test(`LOCAL access receipts stay safe in reloaded history in ${theme}`, async ({
    page,
    baseURL,
  }, info) => {
    await appearance(page, theme);
    const boundary = new LocalStartup();
    const github = 'api-github';
    const lean = 'lean4human';
    const defaults = ['chrono-llm-public', 'ornn-api'];
    const receipts = [
      {
        id: `aar_${'a'.repeat(64)}`,
        service: github,
        delivered: [...defaults, github],
        label: 'GitHub',
      },
      {
        id: `aar_${'b'.repeat(64)}`,
        service: lean,
        delivered: [...defaults, github, lean],
        label: 'Lean4Human',
      },
    ];
    boundary.agent = { ...boundary.agent, reach: [...defaults, github, lean] };
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/profile-authoring/services', (route) =>
      route.fulfill({
        json: receipts.map(({ service, label }) => ({
          id: service,
          catalog_id: service,
          name: label,
        })),
      }),
    );
    let listed = receipts;
    await page.route(requests, (route) =>
      route.fulfill({
        json: {
          items: listed.map(({ id, service }, index) => ({
            id,
            agent_id: boundary.agent.id,
            status: 'succeeded',
            services: [service],
            reason: 'Synthetic access request.',
            conversation_sequence: index === 0 && listed.length === 2 ? 3 : 7,
          })),
        },
      }),
    );
    const turns = receipts.map(({ id, delivered }, index) => {
      const sequence = 1 + index * 4;
      const content = `The owner approved service access request ${id}. The updated agent key has been delivered to this Sandbox with access to: ${delivered.join(', ')}. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.`;
      const prompt = index === 0 ? 'Earlier conversation' : 'Later conversation';
      return {
        turn_sequence: sequence,
        started_at: localTime,
        owner_message: prompt,
        agent_messages: [],
        messages: [
          { sequence: sequence + 1, role: 'user', content: prompt, appended_at: localTime },
          { sequence: sequence + 3, role: 'user', content, appended_at: localTime },
        ],
        outcome: { type: 'completed', at: localTime },
      };
    });
    await page.route('**/api/v1/agents/agt_contract/transcript', (route) =>
      route.fulfill({
        json: { agent_id: boundary.agent.id, through_seq: 9, turns },
      }),
    );
    await page.goto('/agents/agt_contract');
    await expect(page.getByText('Access active · GitHub', { exact: true })).toBeVisible();
    await page.reload();
    const githubLine = page.getByText('Access active · GitHub', { exact: true });
    const leanLine = page.getByText('Access active · Lean4Human', { exact: true });
    await expect(page.getByText('Earlier conversation', { exact: true })).toBeVisible();
    await expect(githubLine).toHaveCount(1);
    await expect(leanLine).toHaveCount(1);
    const raw = page.getByText(
      /The owner approved service access request|Continue the original task in this conversation|aar_[ab]{64}/,
    );
    await expect(raw).toHaveCount(0);
    const disclosure = page.getByRole('button', { name: 'Service access update', exact: true });
    await expect(disclosure).toHaveCount(0);
    await page.screenshot({
      path: info.outputPath(`access-history-1440-${theme}.png`),
      animations: 'disabled',
    });
    listed = [receipts[1]!];
    await page.reload();
    await expect(leanLine).toHaveCount(1);
    await expect(raw).toHaveCount(0);
    await expect(githubLine).toHaveCount(0);
    await expect(disclosure).toHaveAttribute('aria-expanded', 'false');
    await page.screenshot({
      path: info.outputPath(`access-details-closed-1440-${theme}.png`),
      animations: 'disabled',
    });

    const original = turns[0]?.messages[1]?.content;
    if (!original) throw new Error('Expected the original GitHub message.');
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await disclosure.press('Enter');
    await expect(disclosure).toHaveAttribute('aria-expanded', 'true');
    const text = page.getByText(original, { exact: true });
    await expect(text).toBeVisible();
    await expect(leanLine).toHaveCount(1);
    await page.screenshot({
      path: info.outputPath(`access-details-open-1440-${theme}.png`),
      animations: 'disabled',
    });
    const copy = text.locator('..').getByRole('button', { name: 'Copy content', exact: true });
    await copy.click();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(original);
    await disclosure.press('Space');
    await expect(disclosure).toHaveAttribute('aria-expanded', 'false');
    await expect(raw).toHaveCount(0);
  });
}
