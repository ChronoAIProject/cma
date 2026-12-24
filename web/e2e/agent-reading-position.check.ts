import { expect, test, type Locator } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const paragraph = 'This paragraph gives the conversation enough height to scroll.';
const offsetFromTop = (anchor: Locator) =>
  anchor.evaluate((element) => {
    const scroller = element.closest('.agent-surface__conversation')!;
    return element.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
  });
const distanceFromEnd = (scroller: Locator) =>
  scroller.evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);
const scrollTop = (scroller: Locator) => scroller.evaluate((element) => element.scrollTop);

test('LOCAL a transcript commit during a pointer click preserves the tool disclosure target', async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error('The transcript check requires a local preview');
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  fixture.append({ type: 'message', role: 'user', content: 'Inspect the project.' });
  fixture.append({
    type: 'tool_started',
    call_id: 'read',
    title: 'Read package',
    kind: 'read',
    status: 'running',
  });
  fixture.append({ type: 'tool_updated', call_id: 'read', status: 'completed', title: null });
  fixture.append({ type: 'message', role: 'assistant', content: `${paragraph}\n\n`.repeat(70) });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });

  try {
    await fixture.route(page, baseURL);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    const scroller = page.locator('.agent-surface__conversation');
    await expect.poll(() => distanceFromEnd(scroller)).toBeLessThanOrEqual(2);
    const group = page.getByRole('button', { name: 'View activity' });
    await expect(group).toHaveAttribute('aria-expanded', 'false');

    // Suppress scroll delivery so the layout commit observes the new offset first.
    await group.evaluate((button) => {
      const scroller = button.closest('.agent-surface__conversation');
      scroller?.addEventListener('scroll', (event) => event.stopImmediatePropagation(), {
        capture: true,
      });
      button.scrollIntoView({ block: 'center' });
    });
    expect(await distanceFromEnd(scroller)).toBeGreaterThan(48);
    const bounds = await group.boundingBox();
    if (!bounds) throw new Error('Missing tool disclosure bounds');
    await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
    await page.mouse.down();
    fixture.append({ type: 'message', role: 'assistant', content: 'Transcript update' });
    await expect(page.getByText('Transcript update', { exact: true })).toBeAttached();
    await page.mouse.up();

    await expect(group).toHaveAttribute('aria-expanded', 'true');
    await expect(
      page
        .getByRole('dialog', { name: 'Activity' })
        .getByRole('button', { name: 'Step 1 Completed' }),
    ).toBeInViewport();
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

for (const navigation of [
  'metadata only',
  'wheel',
  'Shift+Tab from the composer',
  'forward Tab after a pause',
] as const) {
  test(`LOCAL held replay keeps the correct reading position after ${navigation}`, async ({
    page,
    baseURL,
  }) => {
    if (!baseURL) throw new Error('The transcript check requires a local preview');
    const fixture = new LocalAgentV2();
    const document = {
      id: `delivery_${'b'.repeat(64)}`,
      reference: {
        agent_id: 'agt_contract',
        resource: { kind: 'document', id: `doc_${'c'.repeat(32)}`, revision: 1 },
        name: 'Preview report.md',
        media_type: 'text/markdown',
        size_bytes: 3,
        sha256: 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
      },
      status: 'version_changed',
    };
    const hasDeliverable = navigation === 'metadata only' || navigation === 'wheel';
    const marker = Buffer.from(JSON.stringify(document.reference)).toString('base64url');
    const turns = Array.from({ length: 12 }, (_, index) => {
      const sequence = fixture.items.length + 1;
      const owner = `Request ${index + 1}`;
      const answer = `Answer ${index + 1}\n\n${Array(5).fill(paragraph).join('\n\n')}${
        index === 0 && hasDeliverable ? `\n<!--cma-deliverable:v1:${marker}-->` : ''
      }`;
      fixture.append({ type: 'turn_started', turn_sequence: sequence });
      fixture.append({ type: 'message', role: 'user', content: owner });
      fixture.append({ type: 'message', role: 'assistant', content: answer });
      fixture.append({ type: 'turn_completed', turn_sequence: sequence });
      return {
        turn_sequence: sequence,
        started_at: fixture.started,
        owner_message: owner,
        agent_messages: [answer],
        messages: [
          { sequence: sequence + 1, role: 'user', content: owner, appended_at: fixture.started },
          {
            sequence: sequence + 2,
            role: 'assistant',
            content: answer,
            appended_at: fixture.started,
          },
        ],
        outcome: { type: 'completed', at: fixture.started },
      };
    });
    try {
      await page.setViewportSize({ width: 390, height: 1000 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL);
      await page.route('**/api/v1/agents/agt_contract/transcript', (route) =>
        route.fulfill({
          json: { agent_id: 'agt_contract', through_seq: fixture.items.length, turns },
        }),
      );
      await page.route('**/api/v1/agents/agt_contract/answers/event%3A3/deliverables', (route) =>
        route.fulfill({
          json: {
            agent_id: 'agt_contract',
            answer_id: 'event:3',
            turn_sequence: 1,
            items: [document],
          },
        }),
      );
      const scroller = page.locator('.agent-surface__conversation');
      const savedAnchor = page.locator('[data-message-key="message:event:27"]');
      const latest = page.getByText('Answer 12', { exact: true });
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(latest).toBeVisible();
      await savedAnchor.evaluate((element) => {
        const scroller = element.closest('.agent-surface__conversation');
        if (!scroller) throw new Error('Missing conversation scroller');
        element.scrollIntoView({ block: 'start' });
        scroller.scrollTop += 29;
      });
      const savedOffset = await offsetFromTop(savedAnchor);
      expect(Math.abs(savedOffset + 29)).toBeLessThanOrEqual(2);
      await expect.poll(() => distanceFromEnd(scroller)).toBeGreaterThan(200);

      fixture.holdSnapshot = true;
      await page.reload();
      await expect.poll(() => fixture.snapshotPending).toBe(true);
      if (hasDeliverable) {
        await expect(
          page.getByRole('button', { name: 'Download Preview report.md' }),
        ).toBeVisible();
        await expect.poll(() => scrollTop(scroller)).toBeGreaterThan(1);
      }
      let anchor = savedAnchor;
      let expectedOffset = savedOffset;
      let focusedControl: Locator | undefined;
      if (navigation === 'wheel') {
        const before = await scrollTop(scroller);
        const bounds = await scroller.boundingBox();
        if (!bounds) throw new Error('Missing conversation bounds');
        await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
        await page.mouse.wheel(0, 720);
        await expect.poll(() => scrollTop(scroller)).toBeGreaterThan(before + 600);
        anchor = page.locator('[data-message-key="message:event:11"]');
        expectedOffset = await offsetFromTop(anchor);
      } else if (!hasDeliverable) {
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeFocused();
        const before = await scrollTop(scroller);
        const focusedButton = scroller.locator('button:focus');
        if (navigation === 'Shift+Tab from the composer') {
          await page.keyboard.press('Shift+Tab');
        } else {
          for (let step = 0; step < 30 && (await focusedButton.count()) === 0; step++) {
            await page.keyboard.press('Tab');
          }
          await expect(focusedButton).toBeInViewport();
          expect(await scrollTop(scroller)).toBe(before);
          // Let the input window for the first Tab expire before navigating further.
          await page.waitForTimeout(450);
          for (let step = 0; step < 12 && (await scrollTop(scroller)) === before; step++) {
            await page.keyboard.press('Tab');
          }
        }
        await expect(focusedButton).toBeInViewport();
        await expect.poll(() => scrollTop(scroller)).toBeGreaterThan(before + 1);
        await focusedButton.evaluate((button) =>
          button.setAttribute('data-focus-before-replay', ''),
        );
        focusedControl = scroller.locator('[data-focus-before-replay]');
      }
      fixture.releaseSnapshot();
      await expect.poll(() => fixture.streams.size).toBe(1);
      if (focusedControl) {
        await expect(focusedControl).toBeFocused();
        await expect(focusedControl).toBeInViewport();
      } else {
        await expect
          .poll(async () => Math.abs((await offsetFromTop(anchor)) - expectedOffset))
          .toBeLessThanOrEqual(2);
      }
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`LOCAL conversation reload preserves reading position at ${width}px in ${colorScheme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      for (let turn = 1; turn <= 6; turn += 1) {
        const sequence = fixture.items.length + 1;
        fixture.append({ type: 'turn_started', turn_sequence: sequence });
        fixture.append({ type: 'message', role: 'user', content: `Request ${turn}` });
        fixture.append({
          type: 'message',
          role: 'assistant',
          content: `Answer ${turn}\n\n${Array(12).fill(paragraph).join('\n\n')}`,
        });
        fixture.append({ type: 'turn_completed', turn_sequence: sequence });
      }
      try {
        await page.setViewportSize({ width, height: 850 });
        await page.emulateMedia({ colorScheme, reducedMotion: 'reduce' });
        await page.addInitScript(
          (theme) => localStorage.setItem('cma:appearance', theme),
          colorScheme,
        );
        await fixture.route(page, baseURL!);
        const scroller = page.locator('.agent-surface__conversation');
        const anchor = page.locator('[data-message-key="message:event:11"]');
        const latest = page.getByText('Answer 6', { exact: true });
        await page.goto('/agents/agt_contract');
        await expect(latest).toBeVisible();
        await expect.poll(() => distanceFromEnd(scroller)).toBeLessThanOrEqual(2);
        await anchor.evaluate((element) => {
          element.scrollIntoView({ block: 'start' });
          element.closest('.agent-surface__conversation')!.scrollTop += 29;
        });
        const savedOffset = await offsetFromTop(anchor);
        expect(Math.abs(savedOffset + 29)).toBeLessThanOrEqual(2);
        await expect.poll(() => distanceFromEnd(scroller)).toBeGreaterThan(200);
        await page.screenshot({ path: info.outputPath('before-reload.png') });
        const savedTop = await scrollTop(scroller);

        // Hold rich history so a partial preview cannot consume the saved anchor.
        // Change the height above it to distinguish an anchor from an absolute offset.
        const firstAnswer = fixture.items[2]!;
        firstAnswer.kind.content = `${String(firstAnswer.kind.content)}\n\n${Array(4).fill(paragraph).join('\n\n')}`;
        fixture.holdSnapshot = true;
        await page.reload();
        await expect.poll(() => fixture.snapshotPending).toBe(true);
        await expect(anchor).toHaveCount(0);
        fixture.releaseSnapshot();
        await expect(anchor).toBeVisible();
        await expect
          .poll(async () => Math.abs((await offsetFromTop(anchor)) - savedOffset))
          .toBeLessThanOrEqual(2);
        expect(await scrollTop(scroller)).toBeGreaterThan(savedTop + 50);
        await page.screenshot({ path: info.outputPath('after-reload.png') });

        await scroller.evaluate((element) => {
          element.scrollTop = element.scrollHeight;
        });
        await expect.poll(() => distanceFromEnd(scroller)).toBeLessThanOrEqual(2);
        await page.screenshot({ path: info.outputPath('following.png') });
        await page.reload();
        await expect(latest).toBeVisible();
        await expect.poll(() => distanceFromEnd(scroller)).toBeLessThanOrEqual(2);

        if (width === 390 && colorScheme === 'light') {
          await anchor.evaluate((element) => element.scrollIntoView({ block: 'start' }));
          await expect.poll(() => distanceFromEnd(scroller)).toBeGreaterThan(200);
          await page.screenshot({ path: info.outputPath('before-fallback.png') });
          const fallbackTop = await scrollTop(scroller);
          // The protocol keeps the cursor when an event's content is unavailable.
          Object.assign(fixture.items[10]!, { kind: null });
          await page.reload();
          await expect(latest).toBeVisible();
          await expect(anchor).toHaveCount(0);
          await expect
            .poll(async () => Math.abs((await scrollTop(scroller)) - fallbackTop))
            .toBeLessThanOrEqual(2);
        }
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
