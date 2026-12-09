import { setTimeout as delay } from 'node:timers/promises';
import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

test.skip(({ browserName }) => browserName !== 'chromium', 'Uses Chromium lifecycle controls');
test.use({ headless: true });

const agent = 'agt_contract';
const answer = 'event:3';
const feedback = '**/api/v1/agents/agt_contract/message-feedback?*';
const answerText = 'Here is the result.';
const reference = {
  agent_id: agent,
  resource: { kind: 'live_file', path: 'result.txt' },
  name: 'result.txt',
  media_type: 'application/octet-stream',
  size_bytes: 3,
  sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
};

function gate() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

async function setup(page: Page, baseURL: string, content = answerText) {
  const fixture = new LocalStartup();
  fixture.events = [
    { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
    { seq: 2, appended_at: localTime, kind: { type: 'owner_message', content: 'Review this.' } },
    { seq: 3, appended_at: localTime, kind: { type: 'agent_message', content } },
    { seq: 4, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 1 } },
  ];
  await fixture.route(page, baseURL);
  const started = gate();
  const resume = gate();
  let armed = false;
  await page.route('**/auth/session', async (route) => {
    if (armed) {
      armed = false;
      started.release();
      await Promise.all([delay(350), resume.pending]);
    }
    await route.fallback();
  });
  async function refocus(check: () => Promise<void>) {
    const cdp = await page.context().newCDPSession(page);
    try {
      await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: false });
      await cdp.send('Page.setWebLifecycleState', { state: 'frozen' });
      armed = true;
      await cdp.send('Page.setWebLifecycleState', { state: 'active' });
      await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
      // Headless activation does not reliably emit the OS window focus event.
      await page.evaluate(() => window.dispatchEvent(new FocusEvent('focus')));
      await started.pending;
      await check();
    } finally {
      resume.release();
      await cdp.detach();
    }
  }
  return { refocus, fixture };
}

test('retains the saved vote while the Agent session is revalidated', async ({ page, baseURL }) => {
  const { refocus, fixture } = await setup(page, baseURL!);
  await page.route(feedback, (route) =>
    route.fulfill({ json: { items: [{ message_id: answer, vote: 'up' }], next: null } }),
  );
  await page.goto('/agents/' + agent);
  const helpful = page.getByRole('button', { name: 'Helpful', exact: true });
  await expect(helpful).toHaveAttribute('aria-pressed', 'true');
  await refocus(async () => {
    await expect(helpful).toBeDisabled();
    await expect(helpful).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByRole('button', { name: 'Retry feedback' })).toHaveCount(0);
  });
  await expect(helpful).toBeEnabled();
  await expect(helpful).toHaveAttribute('aria-pressed', 'true');
  expect(fixture.errors).toEqual([]);
});

test('resumes an interrupted list of answer deliverables', async ({ page, baseURL }) => {
  const marker = Buffer.from(JSON.stringify(reference)).toString('base64url');
  const { refocus, fixture } = await setup(
    page,
    baseURL!,
    answerText + '\n<!--cma-deliverable:v1:' + marker + '-->',
  );
  const initial = gate();
  const release = gate();
  let reads = 0;
  await page.route('**/api/v1/agents/agt_contract/answers/*/deliverables', async (route) => {
    if (++reads === 1) {
      initial.release();
      await release.pending;
    }
    await route.fulfill({
      json: {
        agent_id: agent,
        answer_id: answer,
        turn_sequence: 1,
        items: [{ id: 'delivery_' + 'a'.repeat(64), reference, status: 'ready' }],
      },
    });
  });
  await page.goto('/agents/' + agent);
  await expect(page.getByText(answerText, { exact: true })).toBeVisible();
  await initial.pending;
  try {
    await refocus(async () => {
      await delay(100);
      expect(reads).toBe(1);
      await expect(page.getByText('Deliveries unavailable.', { exact: false })).toHaveCount(0);
    });
    await expect(page.getByRole('button', { name: 'Download result.txt' })).toBeVisible();
    expect(reads).toBe(2);
  } finally {
    release.release();
  }
  expect(fixture.errors).toEqual([]);
});

test('resumes an interrupted share-link list in the same dialog', async ({ page, baseURL }) => {
  const { refocus, fixture } = await setup(page, baseURL!);
  const initial = gate();
  const release = gate();
  let reads = 0;
  await page.route('**/api/v1/organizations', (route) => route.fulfill({ json: { items: [] } }));
  await page.route('**/api/v1/agents/agt_contract/share-links**', async (route) => {
    if (++reads === 1) {
      initial.release();
      await release.pending;
    }
    await route.fulfill({ json: { items: [] } });
  });
  await page.goto('/agents/' + agent);
  await page.getByRole('button', { name: 'Share', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Share Agent session' });
  await initial.pending;
  await dialog.getByRole('button', { name: 'Share audience' }).click();
  await page.getByRole('option', { name: 'Organization members', exact: true }).click();
  try {
    await refocus(async () => {
      await expect(page.getByText('Checking Agent access.', { exact: false })).toBeVisible();
      expect(reads).toBe(1);
    });
    await expect(dialog.getByText('No active links.')).toBeVisible();
    await expect(dialog.getByRole('button', { name: 'Share audience' })).toHaveText(
      'Organization members',
    );
    expect(reads).toBe(2);
  } finally {
    release.release();
  }
  expect(fixture.errors).toEqual([]);
});

test('resumes interrupted feedback reasons and retains the draft', async ({ page, baseURL }) => {
  const { refocus, fixture } = await setup(page, baseURL!);
  await page.route(feedback, (route) =>
    route.fulfill({ json: { items: [{ message_id: answer, vote: 'down' }], next: null } }),
  );
  const initial = gate();
  const release = gate();
  let reads = 0;
  await page.route('**/api/v1/agents/agt_contract/messages/*/feedback', async (route) => {
    expect(route.request().method()).toBe('GET');
    if (++reads === 1) {
      initial.release();
      await release.pending;
    }
    return route.fulfill({
      json: {
        viewer_id: 'local-owner',
        agent_id: agent,
        message_id: answer,
        vote: 'down',
        version: 1,
        reasons: ['inaccurate'],
        comment: 'Check the calculation.',
        updated_at: localTime,
        request_id: null,
      },
    });
  });
  await page.goto('/agents/' + agent);
  const reasons = page.getByRole('dialog', { name: 'Reasons for improvement' });
  const edit = page.getByRole('button', { name: 'Needs improvement', exact: true });
  await expect(edit).toHaveAttribute('aria-pressed', 'true');
  await edit.click();
  await initial.pending;
  const comment = reasons.getByRole('textbox');
  await comment.fill('My unsaved draft');
  try {
    await refocus(async () => {
      await expect(reasons.getByText('Loading reasons…')).toBeVisible();
      await expect(reasons.getByRole('button', { name: 'Reload feedback' })).toHaveCount(0);
      await expect(reasons.getByRole('button', { name: 'Save reasons' })).toBeDisabled();
      expect(reads).toBe(1);
    });
    await expect(reasons.getByRole('button', { name: 'Save reasons' })).toBeEnabled();
    await expect(comment).toHaveValue('My unsaved draft');
    expect(reads).toBe(2);
  } finally {
    release.release();
  }
  expect(fixture.errors).toEqual([]);
});
