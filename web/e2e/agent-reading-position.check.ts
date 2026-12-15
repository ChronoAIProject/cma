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

  try {
    await fixture.route(page, baseURL);
    await page.goto('/agents/agt_contract');
    await expect.poll(() => fixture.streams.size).toBe(1);
    const scroller = page.locator('.agent-surface__conversation');
    await expect.poll(() => distanceFromEnd(scroller)).toBeLessThanOrEqual(2);
    const group = page.getByRole('button', { name: /^Read 1 file\b/ });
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
    await expect(page.getByRole('article', { name: 'Tool call: Read package' })).toBeInViewport();
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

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
