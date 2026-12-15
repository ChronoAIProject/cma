import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const theme of ['light', 'dark']) {
  test(`LOCAL ${theme}: queue ordinary input during an active response without steering it`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const queue = page.getByRole('button', { name: 'Queue message', exact: true });
      const stop = page.getByRole('button', { name: 'Stop response', exact: true });
      const stopScope = 'Running Sandbox commands may continue.';
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(field).toHaveValue('');
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
      );
      await expect(queue).toHaveCount(0);
      await expect(stop).toBeEnabled();
      const darkBody = page.locator('body[data-ds-dark-theme]');
      await expect(darkBody).toHaveCount(theme === 'dark' ? 1 : 0);
      for (const width of [390, 1600, 320]) {
        await page.setViewportSize({ width, height: width === 1600 ? 1000 : 844 });
        await expect(stop).toBeEnabled();
        // Finish the frame's resize measurement and column transition before
        // comparing the controls at this viewport width.
        await page.locator('.frame').evaluate(async (frame) => {
          await document.fonts.ready;
          await new Promise<void>((resolve) => {
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          });
          await Promise.all(frame.getAnimations().map((animation) => animation.finished));
        });
        await expect(field).toHaveAttribute('placeholder', /follow-up.*queued/);
        await field.focus();
        await page.getByRole('button', { name: 'Steering mode: Queue' }).click();
        const modes = page.getByRole('menu', { name: 'Steering mode' });
        await expect(modes).toBeInViewport({ ratio: 1 });
        await page.getByRole('menuitemradio', { name: /Interrupt/ }).click();
        await expect(field).toHaveAttribute('placeholder', 'Interrupt with a new message');
        await page.getByRole('button', { name: 'Steering mode: Interrupt' }).click();
        await expect(modes).toBeInViewport({ ratio: 1 });
        await page.getByRole('menuitemradio', { name: /Queue/ }).click();
        await expect(field).toHaveAttribute('placeholder', /follow-up.*queued/);
        await page.screenshot({
          path: info.outputPath(`follow-up-placeholder-${theme}-${width}.png`),
          animations: 'disabled',
        });
        const { visible, required } = await field.evaluate((node: HTMLTextAreaElement) => {
          // Measure native wrapping with the placeholder as textarea content.
          const measure = node.cloneNode() as HTMLTextAreaElement;
          measure.removeAttribute('id');
          measure.value = node.placeholder;
          Object.assign(measure.style, {
            position: 'absolute',
            visibility: 'hidden',
            width: getComputedStyle(node).width,
            height: '0',
            minHeight: '0',
            overflow: 'hidden',
          });
          node.after(measure);
          const required = measure.scrollHeight;
          measure.remove();
          return { visible: node.clientHeight, required };
        });
        expect
          .soft(visible, `Follow-up placeholder at ${width}px in ${theme}`)
          .toBeGreaterThanOrEqual(required);
        const stopBox = await stop.boundingBox();
        await stop.focus();
        await expect(stop).toHaveAccessibleDescription(stopScope);
        await expect(stop).toHaveAttribute('title', `Stop response. ${stopScope}`);
        await field.focus();
        await expect(stop).toHaveAccessibleDescription(`Esc to stop ${stopScope}`);
        await expect(stop).toHaveAttribute('title', `Stop response (Esc). ${stopScope}`);
        await field.fill('Continue with this after the active response');
        await expect(field).toHaveValue('Continue with this after the active response');
        await expect(queue).toBeEnabled();
        expect(await queue.boundingBox()).toEqual(stopBox);
        await expect(stop).toHaveCount(0);
        await expect(page.getByText(stopScope, { exact: true })).toHaveCount(0);
        await expect
          .poll(() =>
            queue.evaluate((element) => {
              const box = element.getBoundingClientRect();
              return (
                box.left >= 0 &&
                box.right <= innerWidth &&
                box.top >= 0 &&
                box.bottom <= innerHeight
              );
            }),
          )
          .toBe(true);
        await page.screenshot({
          path: info.outputPath(`queued-composer-${theme}-${width}.png`),
          animations: 'disabled',
        });
        await field.fill('');
      }
      for (const viewport of [
        { width: 390, height: 844 },
        { width: 195, height: 422 },
      ]) {
        await page.setViewportSize(viewport);
        await field.focus();
        await expect(page.getByRole('button', { name: 'More Agent actions' })).toBeInViewport({
          ratio: 1,
        });
        let previousRow = 0;
        for (const name of [
          'Attach files',
          /^Model and reasoning effort:/,
          'Permission mode',
          'Context usage',
          'Turn token usage',
          /^Steering mode:/,
          'Stop response',
        ]) {
          await page.keyboard.press('Tab');
          const control = page.getByRole('button', { name });
          await expect(control).toBeFocused();
          await expect(control).toBeInViewport({ ratio: 1 });
          const row = await control.evaluate((element) => {
            const bounds = element.getBoundingClientRect();
            const scroller = element.closest('.agent-surface__input');
            return bounds.top + bounds.height / 2 + (scroller?.scrollTop ?? 0);
          });
          expect(row).toBeGreaterThanOrEqual(previousRow);
          previousRow = row;
        }
      }
      await page.setViewportSize({ width: 390, height: 844 });
      await field.fill('Continue with this after the active response');
      await expect(queue).toBeEnabled();
      expect(fixture.writes).toHaveLength(0);
      await field.press('Enter');
      await expect(field).toHaveValue('');
      await expect(
        page.getByRole('button', { name: 'Remove queued message 1', exact: true }),
      ).toBeEnabled();
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.writes[0]!.path).toBe('/api/v2/agents/agt_contract/responses');
      expect(fixture.writes[0]!.body).toEqual({
        input: 'Continue with this after the active response',
        stream: true,
      });
      await expect(page.getByRole('status').filter({ hasText: /^Working$/ })).toBeVisible();
      await expect(stop).toBeEnabled();
      fixture.append({
        type: 'tool_started',
        call_id: 'ongoing',
        title: 'Continue original work',
        kind: 'execute',
        status: 'running',
      });
      fixture.append({
        type: 'tool_updated',
        call_id: 'ongoing',
        title: null,
        status: 'running',
        output: { text: 'Recorded command output', truncated: false },
      });
      await expect(page.getByLabel('Latest recorded output')).toHaveText('Recorded command output');
      const activity = page.getByRole('button', { name: 'View activity', exact: true });
      await page.setViewportSize({ width: 195, height: 422 });
      const transcript = page.locator('.agent-surface__conversation');
      await expect
        .poll(() => transcript.evaluate((element) => element.clientHeight))
        .toBeGreaterThanOrEqual(64);
      for (const control of [activity, field, stop]) {
        await expect(control).toBeInViewport({ ratio: 1 });
      }
      // Let the transcript's resize observer settle before tabbing through history.
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await page.getByRole('button', { name: 'More Agent actions' }).focus();
      for (const control of [
        transcript.getByRole('button', { name: /Continue original work/ }),
        transcript.getByRole('button', { name: 'View in Operations' }),
        activity,
      ]) {
        await page.keyboard.press('Tab');
        await expect(control).toBeFocused();
        await expect(control).toBeInViewport({ ratio: 1 });
      }
      const remove = page.getByRole('button', { name: 'Remove queued message 1', exact: true });
      await remove.focus();
      await expect(remove).toBeInViewport({ ratio: 1 });
      await page.setViewportSize({ width: 390, height: 844 });
      await activity.click();
      await expect(page.locator('.thinking__activity')).toContainText('Continue original work');
      await field.fill('Keep this next draft');
      await page.getByRole('button', { name: 'Remove queued message 1', exact: true }).click();
      await expect(
        page.getByRole('button', { name: 'Remove queued message 1', exact: true }),
      ).toHaveCount(0);
      await expect(field).toHaveValue('Keep this next draft');
      await expect(queue).toBeEnabled();
      await expect(stop).toHaveCount(0);
      expect(fixture.writes.filter((write) => write.path.endsWith('/controls'))).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);

      fixture.append({ type: 'tool_updated', call_id: 'ongoing', title: null, status: 'failed' });
      fixture.append({ type: 'message', role: 'assistant', content: 'The command failed.' });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await page.setViewportSize({ width: 195, height: 422 });
      const failedSummary = transcript.getByRole('button', {
        name: 'Ran 1 command Duration unavailable · 1 failed',
        exact: true,
      });
      await failedSummary.focus();
      await expect(failedSummary).toBeFocused();
      await failedSummary.scrollIntoViewIfNeeded();
      await expect(failedSummary).toBeInViewport({ ratio: 1 });

      const actions = transcript.getByRole('group', { name: 'Message actions', exact: true });
      const copy = actions.getByRole('button', { name: 'Copy content', exact: true });
      const helpful = actions.getByRole('button', { name: 'Helpful', exact: true });
      const improve = actions.getByRole('button', { name: 'Needs improvement', exact: true });
      await expect(improve).toBeEnabled();
      await copy.scrollIntoViewIfNeeded();
      await copy.focus();
      await page.keyboard.press('Tab');
      await expect(helpful).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(improve).toBeFocused();
      await expect
        .poll(() => transcript.evaluate((element) => element.scrollWidth - element.clientWidth))
        .toBe(0);
      await expect(improve).toBeInViewport({ ratio: 1 });
      for (const control of [improve, helpful, copy, failedSummary]) {
        await control.focus();
        await control.scrollIntoViewIfNeeded();
        await expect(control).toHaveCSS('outline-width', '2px');
        await expect(control).toHaveCSS('outline-offset', '-4px');
        await expect(control).toHaveCSS('box-shadow', 'none');
        expect(
          await control.evaluate((node) => {
            const button = node.getBoundingClientRect();
            const port = node.closest('.agent-surface__conversation')!.getBoundingClientRect();
            const inset = 4;
            return (
              button.left + inset >= port.left &&
              button.right - inset <= port.right &&
              button.top + inset >= port.top &&
              button.bottom - inset <= port.bottom
            );
          }),
        ).toBe(true);
      }
      expect(
        await failedSummary.evaluate((button) => {
          const bounds = button.getBoundingClientRect();
          const inset = -parseFloat(getComputedStyle(button).outlineOffset);
          const range = document.createRange();
          const labels = button.querySelectorAll(':scope > span:not([aria-hidden])');
          return Array.from(labels, (label) => {
            range.selectNodeContents(label);
            return Array.from(range.getClientRects()).every(
              (line) => line.left >= bounds.left + inset && line.right <= bounds.right - inset,
            );
          });
        }),
      ).toEqual([true, true, true]);
      await page.screenshot({ path: info.outputPath('failed-summary-focus.png') });
    } finally {
      await fixture.close(page);
    }
  });
}

for (const { theme, textSize } of [
  { theme: 'light', textSize: 'medium' },
  { theme: 'dark', textSize: 'medium' },
  { theme: 'light', textSize: 'large' },
  { theme: 'dark', textSize: 'large' },
]) {
  const larger = textSize === 'large';
  test(`LOCAL ${theme}${larger ? ' Larger text' : ''}: long draft scrolls inside the fixed box without moving its controls or covering history`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    try {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript(
        (size) => localStorage.setItem('cma:system-text-size', size),
        textSize,
      );
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await expect(page.locator('html')).toHaveAttribute('data-system-text-size', textSize);
      await expect(field).toBeEnabled();
      await expect(page.getByRole('button', { name: 'Attach files' })).toBeEnabled();
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      for (const width of [1440, 390, 320]) {
        await page.setViewportSize({ width, height: 900 });
        await field.fill('');
        // The frame measures its columns in ResizeObserver; finish that layout
        // before comparing bounds for the empty and populated draft.
        await page.evaluate(
          () =>
            new Promise<void>((resolve) => {
              requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
            }),
        );
        const initial = await field.boundingBox();
        const control = await send.boundingBox();
        const box = page.locator('.agent-composer__box');
        const seat = await box.boundingBox();
        if (larger && width <= 390) expect(initial?.height).toBeGreaterThan(72);
        else expect(initial?.height).toBe(72);
        expect(control?.height).toBe(width > 480 ? 34 : 44);
        const padding = await field.evaluate((element) => {
          const style = getComputedStyle(element);
          return [style.paddingTop, style.paddingBottom];
        });
        expect(padding).toEqual(['12px', '6px']);
        const text = Array.from(
          { length: 25 },
          (_, index) => `Line ${index + 1}: keep my draft.`,
        ).join('\n');
        await field.fill(text);
        expect(await field.boundingBox()).toEqual(initial);
        expect(await box.boundingBox()).toEqual(seat);
        expect(await send.boundingBox()).toEqual(control);
        expect(
          await field.evaluate((element: HTMLTextAreaElement) => {
            element.scrollTop = element.scrollHeight;
            return element.scrollTop;
          }),
        ).toBeGreaterThan(0);
        const conversation = await page.locator('.agent-surface__conversation').boundingBox();
        expect(conversation!.y + conversation!.height).toBeLessThanOrEqual(seat!.y);
        await field.evaluate((element: HTMLTextAreaElement) => {
          element.setSelectionRange(8, 12);
          element.blur();
        });
        await page.mouse.move(0, 0);
        // A multi-line draft keeps its height when the box loses focus.
        expect(await field.boundingBox()).toEqual(initial);
        expect(
          await field.evaluate((element: HTMLTextAreaElement) => [
            element.selectionStart,
            element.selectionEnd,
          ]),
        ).toEqual([8, 12]);
        await expect(field).toHaveValue(text);
        expect(await send.boundingBox()).toEqual(control);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`compact-draft-${theme}-${width}.png`),
          animations: 'disabled',
        });
      }
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL browser clipboard screenshot and dropped file preview, persist, and send together to the same Agent', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.holdInput = true;
  const uploads: {
    path: string;
    name: string;
    size: number;
    key: string;
    type: string;
    bytes: Buffer;
  }[] = [];
  let releaseImage: (() => void) | undefined;
  const imageReady = new Promise<void>((resolve) => {
    releaseImage = resolve;
  });
  let failNotes = true;
  try {
    await fixture.route(page, baseURL!);
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await page.route('**/api/v1/agents/agt_contract/attachments?*', async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      const name = url.searchParams.get('name')!;
      const bytes = request.postDataBuffer()!;
      uploads.push({
        path: url.pathname,
        name,
        size: bytes.byteLength,
        bytes,
        key: request.headers()['idempotency-key']!,
        type: request.headers()['content-type']!,
      });
      if (name === 'image.png') await imageReady;
      if (name === 'notes.txt' && failNotes) {
        failNotes = false;
        return route.fulfill({
          status: 503,
          json: {
            code: 'runtime_unavailable',
            detail: 'Local upload interrupted. Retry the file.',
          },
        });
      }
      const id = `att_${(name === 'image.png' ? 'a' : 'b').repeat(64)}`;
      return route.fulfill({
        status: 201,
        json: {
          id,
          agent_id: 'agt_contract',
          name,
          path: `/home/attachments/agt_contract/${id}/${name}`,
          size_bytes: bytes.byteLength,
          media_type: request.headers()['content-type'],
          sha256: 'c'.repeat(64),
        },
      });
    });
    await page.goto('/agents/agt_contract');
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    await expect(page.getByRole('button', { name: 'Attach files' })).toBeEnabled();
    await field.fill('Read the screenshot and the notes together.');
    // Use the browser clipboard and keyboard paste, not a mocked paste event.
    await page.evaluate(async () => {
      const canvas = document.createElement('canvas');
      canvas.width = 2;
      canvas.height = 2;
      const context = canvas.getContext('2d')!;
      context.fillStyle = '#008000';
      context.fillRect(0, 0, 2, 2);
      const image = await new Promise<Blob>((resolve) =>
        canvas.toBlob((blob) => resolve(blob!), 'image/png'),
      );
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': image })]);
    });
    await field.press(process.platform === 'darwin' ? 'Meta+V' : 'Control+V');
    await expect(page.getByRole('list', { name: 'Attachments' })).toContainText('image.png');
    await expect(page.locator('.composer-attachments__preview img')).toHaveJSProperty(
      'naturalWidth',
      2,
    );
    await expect(send).toBeDisabled();
    expect(fixture.writes).toEqual([]);
    releaseImage!();
    await expect(page.getByRole('list', { name: 'Attachments' })).toContainText('Ready');
    const transfer = await page.evaluateHandle(() => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(['Local attachment note.'], 'notes.txt', { type: 'text/plain' }));
      return transfer;
    });
    await field.dispatchEvent('drop', { dataTransfer: transfer });
    await transfer.dispose();
    await expect(page.getByRole('list', { name: 'Attachments' })).toContainText(
      'Local upload interrupted',
    );
    await expect(send).toBeDisabled();
    await page.getByRole('button', { name: 'Retry', exact: true }).click();
    await expect(send).toBeEnabled();
    expect(uploads).toHaveLength(3);
    expect(uploads[0]!.bytes.subarray(0, 8).toString('hex')).toBe('89504e470d0a1a0a');
    expect(uploads[1]!.bytes.toString()).toBe('Local attachment note.');
    expect(uploads[2]!.key).toBe(uploads[1]!.key);
    expect(
      uploads.every((upload) => upload.path === '/api/v1/agents/agt_contract/attachments'),
    ).toBe(true);
    await send.click();
    await expect.poll(() => fixture.writes.length).toBe(1);
    await expect(field).toHaveValue('');
    await expect(page.getByRole('list', { name: 'Attachments' })).toHaveCount(0);
    const outgoing = page.locator('.message--user').filter({ hasText: 'Sending…' });
    await expect(outgoing).toContainText('Read the screenshot and the notes together.');
    await expect(outgoing).toContainText('image.png');
    await expect(outgoing).toContainText('notes.txt');
    expect(fixture.writes[0]!.path).toBe('/api/v2/agents/agt_contract/responses');
    const input = fixture.writes[0]!.body.input as string;
    expect(input).toContain('Read the screenshot and the notes together.');
    expect(input).toContain(`/home/attachments/agt_contract/att_${'a'.repeat(64)}/image.png`);
    expect(input).toContain(`/home/attachments/agt_contract/att_${'b'.repeat(64)}/notes.txt`);
    await field.fill('Keep my newer draft while the previous files are accepted.');
    fixture.acceptInput();
    await expect(page.locator('.message__delivery')).toHaveText('Sent');
    await expect(field).toHaveValue('Keep my newer draft while the previous files are accepted.');
    await expect(page.getByRole('list', { name: 'Attachments' })).toHaveCount(0);
    expect(fixture.boundary.writes).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    releaseImage?.();
    await fixture.close(page);
  }
});

for (const action of ['button', 'Escape'] as const) {
  test(`LOCAL response Stop: ${action} submits one fenced cancellation and retains its outcome`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    fixture.append(
      { type: 'turn_started', turn_sequence: 1 },
      {
        response_id: 'resp_1',
        command_id: 'cmd_1',
        turn_sequence: 1,
      },
    );
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    let attempts = 0;
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/responses/resp_1/controls', async (route) => {
        if (route.request().method() === 'POST') {
          attempts += 1;
          await pending;
        }
        await route.fallback();
      });
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const stop = page.getByRole('button', { name: 'Stop response', exact: true });
      await expect(stop).toBeEnabled();
      await field.focus();
      await expect(stop).toHaveAttribute(
        'title',
        'Stop response (Esc). Running Sandbox commands may continue.',
      );
      await expect(stop).toHaveAccessibleDescription(
        'Esc to stop Running Sandbox commands may continue.',
      );
      if (action === 'Escape') await field.press('Escape');
      else await stop.click();
      await expect.poll(() => attempts).toBe(1);
      await expect(page.getByRole('button', { name: 'Stopping response' })).toBeDisabled();
      await field.press('Escape');
      await field.press('Escape');
      expect(attempts).toBe(1);
      await expect(page.getByText('Esc to stop', { exact: true })).toHaveCount(0);
      release();
      await expect.poll(() => fixture.writes.length).toBe(1);
      expect(fixture.writes[0]).toMatchObject({
        path: '/api/v2/agents/agt_contract/responses/resp_1/controls',
        body: { turn_sequence: 1, expected_agent_revision: 10, command: { type: 'cancel' } },
      });
      expect(fixture.writes[0]!.key).toBeTruthy();
      const terminal = page.getByRole('status').filter({
        hasText: /^Response interrupted/,
      });
      await expect(terminal).toHaveCount(0);
      fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
      await expect(field).toBeEditable();
      await expect(page.getByText(/Review the conversation before sending/)).toHaveCount(0);
      await expect(page.getByRole('button', { name: /Stop.*response/ })).toHaveCount(0);
      await expect(terminal).toHaveCount(0);
      await page.reload();
      await expect(field).toBeVisible();
      await field.press('Escape');
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      release();
      await fixture.close(page);
    }
  });
}

test('LOCAL unbound response never advertises Stop; focus outside the composer cannot cancel it', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    const field = page.getByRole('textbox', { name: 'Message', exact: true });
    await expect(page.getByRole('button', { name: 'Stop response', exact: true })).toBeDisabled();
    await expect(
      page.getByText('Stop is unavailable because this turn has no bound response.', {
        exact: true,
      }),
    ).toBeVisible();
    await field.press('Escape');
    await expect(page.getByText('Esc to stop', { exact: true })).toHaveCount(0);
    await page.getByRole('button', { name: 'More Agent actions', exact: true }).focus();
    await page.keyboard.press('Escape');
    expect(fixture.writes).toEqual([]);
    await page.reload();
    await expect(page.getByRole('button', { name: 'Stop response', exact: true })).toBeDisabled();
    await expect(page.getByText('Esc to stop', { exact: true })).toHaveCount(0);
    expect(fixture.writes).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});
