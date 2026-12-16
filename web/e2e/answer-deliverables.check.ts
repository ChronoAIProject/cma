import { mkdir, readFile } from 'node:fs/promises';
import { test, expect, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { emulateHidden, heldResponse } from './fe-auth-reads.fixture';

const hash = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';
const first = {
  id: `delivery_${'a'.repeat(64)}`,
  reference: {
    agent_id: 'agt_contract',
    resource: { kind: 'live_file', path: 'result.txt' },
    name: 'result.txt',
    media_type: 'application/octet-stream',
    size_bytes: 3,
    sha256: hash,
  },
  status: 'unchecked',
};
const second = {
  id: `delivery_${'b'.repeat(64)}`,
  reference: {
    ...first.reference,
    resource: { kind: 'document', id: `doc_${'c'.repeat(32)}`, revision: 1 },
    name: 'A very long document title that wraps on a narrow mobile screen.md',
    media_type: 'text/markdown',
  },
  status: 'version_changed',
};
const marker = (item: typeof first | typeof second) =>
  `<!--cma-deliverable:v1:${Buffer.from(JSON.stringify(item.reference)).toString('base64url')}-->`;

for (const appearance of ['light', 'dark'])
  for (const width of [1440, 390]) {
    test(`LOCAL answer deliveries retain versions and save verified bytes at ${width}px in ${appearance}`, async ({
      page,
      baseURL,
    }, testInfo) => {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), appearance);
      const boundary = new LocalStartup();
      const timestamp = '2026-11-03T01:00:00Z';
      boundary.events = [
        { seq: 1, appended_at: timestamp, kind: { type: 'turn_started', turn_sequence: 1 } },
        {
          seq: 2,
          appended_at: timestamp,
          kind: { type: 'owner_message', content: 'Deliver the file.' },
        },
        {
          seq: 3,
          appended_at: timestamp,
          kind: { type: 'agent_message', content: `The file is ready.\n${marker(first)}` },
        },
        { seq: 4, appended_at: timestamp, kind: { type: 'turn_completed', turn_sequence: 1 } },
        { seq: 5, appended_at: timestamp, kind: { type: 'turn_started', turn_sequence: 5 } },
        {
          seq: 6,
          appended_at: timestamp,
          kind: { type: 'owner_message', content: 'Now deliver a document.' },
        },
        {
          seq: 7,
          appended_at: timestamp,
          kind: { type: 'agent_message', content: `The document is ready.\n${marker(second)}` },
        },
        { seq: 8, appended_at: timestamp, kind: { type: 'turn_completed', turn_sequence: 5 } },
      ];
      await boundary.route(page, baseURL!);
      const requests: string[] = [];
      await page.route('**/api/v1/agents/agt_contract/answers/**', (route) => {
        const path = decodeURIComponent(new URL(route.request().url()).pathname);
        requests.push(path);
        const original = path.includes('event:3');
        const item = original ? first : second;
        const identity = {
          agent_id: 'agt_contract',
          answer_id: original ? 'event:3' : 'event:7',
          turn_sequence: original ? 1 : 5,
        };
        if (path.endsWith('/download'))
          return route.fulfill({ contentType: 'application/octet-stream', body: 'abc' });
        return route.fulfill({
          json: path.endsWith('/deliverables')
            ? { ...identity, items: [item] }
            : { ...identity, item },
        });
      });
      await page.goto('/agents/agt_contract');
      await expect(page.getByText('The document is ready.', { exact: true })).toBeVisible();
      const evidence = process.env.CMA_TAB_RETURN_EVIDENCE;
      if (evidence) await mkdir(evidence, { recursive: true });
      if (process.env.CMA_DELIVERABLE_BEFORE === '1') {
        await page.screenshot({
          path: testInfo.outputPath('before.png'),
          fullPage: true,
        });
        return;
      }
      const earlier = page.getByRole('article').filter({ hasText: 'The file is ready.' });
      const download = earlier.getByRole('button', { name: 'Download result.txt' });
      await expect(download).toBeEnabled();
      await expect(earlier.getByText(second.reference.name)).toHaveCount(0);
      await expect(
        page.getByText('Document has a newer revision; download keeps this revision'),
      ).toBeVisible();
      if (width === 390) expect((await download.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      await download.focus();
      await expect(download).toBeFocused();
      const saved = page.waitForEvent('download');
      await page.keyboard.press('Enter');
      const file = await saved;
      expect(file.suggestedFilename()).toBe('result.txt');
      expect(await readFile((await file.path())!, 'utf8')).toBe('abc');
      expect(requests.filter((path) => path.endsWith(first.id))).toHaveLength(2);
      await page.screenshot({
        path: evidence
          ? `${evidence}/after-${width}-${appearance}.png`
          : testInfo.outputPath('after.png'),
        fullPage: true,
      });
      await page.reload();
      await expect(download).toBeEnabled();
      await expect(earlier.getByText(second.reference.name)).toHaveCount(0);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }

test('LOCAL long history fetches visible references only and keeps the reader still when metadata arrives', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 390, height: 1000 });
  const boundary = new LocalStartup();
  const timestamp = '2026-11-03T01:00:00Z';
  boundary.events = Array.from({ length: 80 }, (_, index) => {
    const sequence = index * 4 + 1;
    return [
      {
        seq: sequence,
        appended_at: timestamp,
        kind: { type: 'turn_started', turn_sequence: sequence },
      },
      {
        seq: sequence + 1,
        appended_at: timestamp,
        kind: { type: 'owner_message', content: `Task ${index}` },
      },
      {
        seq: sequence + 2,
        appended_at: timestamp,
        kind: {
          type: 'agent_message',
          content: `Recorded answer ${index}.\n\n${'A durable result stays with its own answer. '.repeat(4)}\n${index % 10 === 0 ? marker(second) : ''}`,
        },
      },
      {
        seq: sequence + 3,
        appended_at: timestamp,
        kind: { type: 'turn_completed', turn_sequence: sequence },
      },
    ];
  }).flat();
  await boundary.route(page, baseURL!);
  const requests: string[] = [];
  let release: (() => void) | undefined;
  await page.route('**/api/v1/agents/agt_contract/answers/**', async (route) => {
    const path = decodeURIComponent(new URL(route.request().url()).pathname);
    requests.push(path);
    await new Promise<void>((resolve) => {
      release = resolve;
    });
    const answer = /answers\/(event:\d+)/.exec(path)![1]!;
    await route.fulfill({
      json: {
        agent_id: 'agt_contract',
        answer_id: answer,
        turn_sequence: Number(answer.slice(6)) - 2,
        items: [second],
      },
    });
  });
  await page.goto('/agents/agt_contract');
  await expect(page.getByText('Recorded answer 79.', { exact: true })).toBeVisible();
  expect(requests).toHaveLength(0);
  const anchor = page.getByText('Recorded answer 41.', { exact: true });
  const pending = page
    .getByRole('article')
    .filter({ hasText: 'Recorded answer 40.' })
    .locator('.answer-deliveries');
  await pending.evaluate((element) => {
    const scroller = element.closest('.agent-surface__conversation')!;
    scroller.scrollTop +=
      element.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 8;
  });
  await expect.poll(() => requests.length).toBe(1);
  await expect(anchor).toBeVisible();
  const before = (await anchor.boundingBox())!.y;
  release!();
  await expect(
    pending.getByRole('button', { name: `Download ${second.reference.name}` }),
  ).toBeVisible();
  await expect
    .poll(async () => Math.abs((await anchor.boundingBox())!.y - before))
    .toBeLessThanOrEqual(2);
  expect(requests).toHaveLength(1);
});

function tabReturnConversation() {
  const boundary = new LocalStartup();
  const timestamp = '2026-11-03T01:00:00Z';
  boundary.events = Array.from({ length: 16 }, (_, index) => {
    const seq = index * 4 + 1;
    return [
      { seq, appended_at: timestamp, kind: { type: 'turn_started', turn_sequence: seq } },
      {
        seq: seq + 1,
        appended_at: timestamp,
        kind: { type: 'owner_message', content: 'Request ' + index },
      },
      {
        seq: seq + 2,
        appended_at: timestamp,
        kind: {
          type: 'agent_message',
          content: index === 5 ? 'The document is ready.\n' + marker(second) : 'Answer ' + index,
        },
      },
      {
        seq: seq + 3,
        appended_at: timestamp,
        kind: { type: 'turn_completed', turn_sequence: seq },
      },
    ];
  }).flat();
  return boundary;
}

async function hideAndReturn(page: Page, onHidden: () => void) {
  const cdp = await page.context().newCDPSession(page);
  try {
    await emulateHidden(page, true);
    onHidden();
    await cdp.send('Page.setWebLifecycleState', { state: 'frozen' });
    await cdp.send('Page.setWebLifecycleState', { state: 'active' });
    await emulateHidden(page, false);
  } finally {
    await cdp.detach();
  }
}

function holdNextRead() {
  return { started: heldResponse(), hold: heldResponse() };
}

const accessPath = '**/api/v1/resource-access/agent/agt_contract';
const deliveriesPath = '**/api/v1/agents/agt_contract/answers/**/deliverables';

function documentDeliveries() {
  return { agent_id: 'agt_contract', answer_id: 'event:23', turn_sequence: 21, items: [second] };
}

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
]) {
  test(
    'LOCAL tab return keeps mounted answer deliveries at ' + viewport.width + 'px',
    async ({ page, baseURL }, testInfo) => {
      await page.setViewportSize(viewport);
      await tabReturnConversation().route(page, baseURL!);
      const account = holdNextRead();
      const proof = holdNextRead();
      const metadata = holdNextRead();
      let returning = false;
      await page.route('**/auth/session', async (route) => {
        if (returning) {
          account.started.release();
          await account.hold.ready;
        }
        await route.fallback();
      });
      await page.route(accessPath, async (route) => {
        if (returning) {
          proof.started.release();
          await proof.hold.ready;
        }
        await route.fallback();
      });
      await page.route(deliveriesPath, async (route) => {
        if (returning) {
          metadata.started.release();
          await metadata.hold.ready;
        }
        await route.fulfill({ json: documentDeliveries() });
      });

      await page.goto('/agents/agt_contract');
      const answer = page.getByRole('article').filter({ hasText: 'The document is ready.' });
      await answer.scrollIntoViewIfNeeded();
      const list = answer.getByRole('list', { name: 'Answer deliverables' });
      const download = list.getByRole('button', { name: 'Download ' + second.reference.name });
      await expect(download).toBeEnabled();
      await page.evaluate(async () => void (await document.fonts.ready));
      if (viewport.width === 390) {
        const name = list.getByRole('button', { name: 'Preview ' + second.reference.name });
        const lines = await name.evaluate((button) => {
          const text = document.createRange();
          text.selectNodeContents(button);
          return new Set(Array.from(text.getClientRects(), (rect) => rect.top)).size;
        });
        expect(lines).toBeGreaterThan(1);
      }
      const audit = await list.evaluateHandle((original) => {
        const row = original.firstElementChild;
        const group = original.parentElement;
        const article = original.closest('article');
        const following = article?.nextElementSibling;
        const viewport = article?.closest<HTMLElement>('.agent-surface__conversation');
        if (!row || !group || !following || !viewport) throw new Error('Missing delivery geometry');
        viewport.scrollTop +=
          group.getBoundingClientRect().top - viewport.getBoundingClientRect().top - 12;
        const top = following.getBoundingClientRect().top;
        const bounds = viewport.getBoundingClientRect();
        if (
          viewport.scrollHeight - viewport.clientHeight - viewport.scrollTop <= 48 ||
          top < bounds.top ||
          top >= bounds.bottom
        )
          throw new Error('The following message must be visible in an unpinned conversation');

        const originalAncestors = new Set<Node>([row, original, following]);
        for (let node: HTMLElement | null = group; node; node = node.parentElement)
          originalAncestors.add(node);
        const measure = () => ({
          listHeight: original.getBoundingClientRect().height,
          groupHeight: group.getBoundingClientRect().height,
          scrollTop: viewport.scrollTop,
          followingTop:
            following.getBoundingClientRect().top - viewport.getBoundingClientRect().top,
        });
        const before = measure();
        const deviation = { listHeight: 0, groupHeight: 0, scrollTop: 0, followingTop: 0 };
        const dimensions = ['listHeight', 'groupHeight', 'scrollTop', 'followingTop'] as const;
        let removed = false;
        let checking = false;
        let frame = 0;
        const inspect = (records: MutationRecord[]) => {
          for (const record of records) {
            for (const node of record.removedNodes) removed ||= originalAncestors.has(node);
            for (const node of record.addedNodes)
              checking ||= node.textContent?.includes('Checking answer deliveries…') === true;
          }
        };
        const observer = new MutationObserver(inspect);
        observer.observe(document.body, { childList: true, subtree: true });
        const sample = () => {
          const current = measure();
          for (const dimension of dimensions)
            deviation[dimension] = Math.max(
              deviation[dimension],
              Math.abs(current[dimension] - before[dimension]),
            );
        };
        const tick = () => {
          sample();
          frame = requestAnimationFrame(tick);
        };
        tick();
        return {
          sample,
          finish() {
            inspect(observer.takeRecords());
            observer.disconnect();
            cancelAnimationFrame(frame);
            sample();
            return { removed, checking, deviation, sameRow: original.firstElementChild === row };
          },
        };
      });
      try {
        await hideAndReturn(page, () => {
          returning = true;
        });
        for (const checkpoint of [account, proof, metadata]) {
          await checkpoint.started.ready;
          await audit.evaluate((value) => value.sample());
          expect
            .soft(await list.count(), 'mounted list while authorization or metadata is pending')
            .toBe(1);
          if (await list.count()) await expect(download).toBeDisabled();
          await page.evaluate(() => new Promise(requestAnimationFrame));
          checkpoint.hold.release();
        }
        await expect(download).toBeEnabled();
        const result = await audit.evaluate((value) => value.finish());
        await testInfo.attach('tab-return-layout.json', {
          body: JSON.stringify(result),
          contentType: 'application/json',
        });
        expect(result, 'original list and row survive the entire tab return').toMatchObject({
          removed: false,
          checking: false,
          sameRow: true,
        });
        for (const [dimension, pixels] of Object.entries(result.deviation))
          expect(pixels, dimension).toBeLessThanOrEqual(1);
      } finally {
        for (const checkpoint of [account, proof, metadata]) checkpoint.hold.release();
        await audit.dispose();
      }
    },
  );
}

test('LOCAL confirmed refusal on tab return clears answer deliveries and preview', async ({
  page,
  baseURL,
}) => {
  await tabReturnConversation().route(page, baseURL!);
  const proof = holdNextRead();
  const preview = holdNextRead();
  let returning = false;
  await page.route(accessPath, async (route) => {
    if (!returning) return route.fallback();
    proof.started.release();
    await proof.hold.ready;
    await route.fulfill({ status: 403, json: { code: 'forbidden', detail: 'Access refused.' } });
  });
  await page.route('**/api/v1/agents/agt_contract/answers/**', async (route) => {
    if (new URL(route.request().url()).pathname.endsWith('/deliverables')) {
      await route.fulfill({ json: documentDeliveries() });
    } else {
      preview.started.release();
      await preview.hold.ready;
      await route.fulfill({ json: { ...documentDeliveries(), item: second } });
    }
  });
  const downloads: string[] = [];
  page.on('download', (download) => downloads.push(download.suggestedFilename()));
  await page.goto('/agents/agt_contract');
  await page.getByText('The document is ready.', { exact: true }).scrollIntoViewIfNeeded();
  const name = page.getByRole('button', { name: 'Preview ' + second.reference.name });
  await name.click();
  const panel = page.getByRole('complementary', { name: 'Deliverable preview' });
  await expect(panel).toBeVisible();
  await preview.started.ready;
  try {
    await hideAndReturn(page, () => {
      returning = true;
    });
    await proof.started.ready;
    await expect(name).toBeDisabled();
    await expect(panel).toHaveCount(0);
    proof.hold.release();
    await expect(page.getByRole('heading', { name: 'Files from this task' })).toHaveCount(0);
    await expect(page.getByText(second.reference.name, { exact: true })).toHaveCount(0);
    preview.hold.release();
    await expect(page.getByText(second.reference.name, { exact: true })).toHaveCount(0);
    expect(downloads).toEqual([]);
  } finally {
    proof.hold.release();
    preview.hold.release();
  }
});
