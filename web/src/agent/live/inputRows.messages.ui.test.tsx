import type { ReactElement } from 'react';
import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { connectionClient } from '../../connections/client';
import { IconLoadingOutline16, IconSendOutline16 } from '../../ui/icons';
import { answerLost, describeRows, idle, inputRows, rowFiles, stages } from './inputRows.fixture';
import type { Stage } from './inputSituations.fixture';

describeRows('messages');

it('has a file for every group', () => {
  expect(rowFiles).toEqual(
    Object.keys(inputRows).map((group) => `./inputRows.${group}.ui.test.tsx`),
  );
});

/** The text can belong to either, so a press on one card says nothing about the other. */
describe('two equal interruptions, of which only one arrived', () => {
  const openPage = stages();
  const { arrange } =
    inputRows.messages[
      'interrupt and send goes out twice with the same text, and only the second one arrives'
    ];
  const open =
    'Continue: Awaiting confirmation: We can’t confirm this message arrived. “Dismiss” hides it here and does not take it back.';
  const left =
    'Continue: Not confirmed: We can’t find out whether this message arrived. The conversation has other messages since then. Check the conversation before you send it again. “Dismiss” hides it here and does not take it back.';
  it.each([
    ['the first', 1, [left, open]],
    ['the second', 2, [open, left]],
  ])('leaves %s to the person after "Try again", and the other as it was', async (...row) => {
    const [, position, cards] = row;
    const stage = await openPage();
    await arrange(stage);
    const before = stage.service.requests.length;
    await stage.press('Try again', position);
    expect(stage.screen().messages).toEqual(['First', 'Continue', ...cards]);
    expect(stage.sent(before)).toEqual([]);
    // That one can go back to the message box now. The other one can still be tried again.
    expect(stage.screen().actions.filter((label) => !/^(Copy|Dismiss)/.test(label))).toEqual(
      position === 1 ? ['Restore to draft', 'Try again'] : ['Try again', 'Restore to draft'],
    );
    expect(stage.service.received()).toEqual(['First (completed)', 'Continue (running)']);
  });

  it.each([1, 2])('keeps the other one if the person puts away card %i', async (position) => {
    const stage = await openPage();
    await arrange(stage);
    await stage.press('Dismiss', position);
    expect(stage.screen().messages).toEqual(['First', 'Continue', open]);
    await stage.reload();
    expect(stage.screen().messages).toEqual(['First', 'Continue', open]);
  });
});

/** Its text is still in the message box, so nothing else on the page says that it was taken. */
describe('a press that waits for a check', () => {
  const openPage = stages();
  const glyphOf = (element: Element) => element.querySelector('svg')!.innerHTML;
  const glyph = (icon: ReactElement) => {
    const { container, unmount } = render(icon);
    const drawn = glyphOf(container);
    unmount();
    return drawn;
  };
  const button = () => screen.getByRole('button', { name: 'Send message' });

  it('turns the loading icon on the button until the message can go out', async () => {
    const row = inputRows.messages['the connections are checked before a message is sent'];
    const stage = await openPage(row.open);
    await stage.type('Hello');
    expect(glyphOf(button())).toBe(glyph(<IconSendOutline16 />));
    await row.arrange(stage);
    expect(stage.screen()).toMatchObject({ box: 'Hello', messages: [] });
    expect(button()).toBeDisabled();
    expect(button()).toHaveAttribute('aria-busy', 'true');
    expect(glyphOf(button())).toBe(glyph(<IconLoadingOutline16 />));
    expect(screen.queryByText('Draft only')).toBeNull();
  });

  it('ends with a sentence if the check has no answer after 15 seconds', async () => {
    vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms) => {
      const limit = new AbortController();
      setTimeout(() => limit.abort(new DOMException('Too late', 'TimeoutError')), ms);
      return limit.signal;
    });
    const { open } = inputRows.messages['the connections are checked before a message is sent'];
    const stage = await openPage(open);
    vi.mocked(connectionClient.check).mockImplementationOnce(
      (_target, _probe, signal) =>
        new Promise((_resolve, reject) => {
          signal?.addEventListener('abort', () => reject(signal.reason as Error));
        }),
    );
    await stage.send('Hello');
    await stage.wait(14_000);
    expect(button()).toHaveAttribute('aria-busy', 'true');
    await stage.wait(1000);
    expect(
      screen.getByText('The connection check timed out. Please try sending again.'),
    ).toBeVisible();
    expect(stage.screen()).toMatchObject({ box: 'Hello', send: 'Send message' });
    await stage.submit();
    expect(stage.sent()).toEqual(['send "Hello", key-1']);
  });

  it('has the usual icon while an ordinary message is on its way', async () => {
    const stage = await openPage();
    stage.service.answers.push({ admitted: true, heard: new Promise<Response>(() => {}) });
    await stage.send('Hello');
    expect(stage.screen()).toMatchObject({ box: '', messages: ['Hello: Sending…'] });
    expect(button()).toHaveAttribute('aria-busy', 'true');
    expect(glyphOf(button())).toBe(glyph(<IconSendOutline16 />));
  });
});

/** Without the details of the Agent there is no conversation, so its error stands alone. */
describe('a message without an answer, whose Agent cannot be read after a page load', () => {
  const openPage = stages();
  it.each([
    {
      name: 'by itself after a failure that passes',
      status: 503,
      error: { actions: ['Try again (disabled)'], status: ['Opening Agent'] },
      again: (stage: Stage) => stage.wait(10_000),
    },
    {
      name: 'with "Try again" after a refusal',
      status: 400,
      error: { actions: ['Try again'], status: [expect.stringMatching(/^Agent unavailable/)] },
      again: (stage: Stage) => stage.press('Try again'),
    },
  ])('is no longer in doubt once the Agent is read again $name', async (row) => {
    const { status, error, again } = row;
    const stage = await openPage();
    const { service } = stage;
    const lost = () => Promise.reject(new TypeError('Failed to fetch'));
    service.answers.push(answerLost);
    service.state.lookups.push(lost, lost, lost);
    await stage.send('Hello');
    await stage.wait(200);
    expect(stage.screen().messages).toEqual([expect.stringMatching(/^Hello: Awaiting/)]);

    service.state.unreadable = status;
    await stage.reload();
    await stage.start(0);
    await stage.finish(0);
    const nothing = { box: 'absent', editable: false, send: 'absent' };
    expect(stage.screen()).toEqual({ ...idle, ...nothing, ...error });

    service.state.unreadable = false;
    service.state.lookups.length = 0;
    await again(stage);
    await stage.wait(1000);
    expect(stage.screen()).toEqual({ ...idle, messages: ['Hello'] });
    expect(stage.sent().filter((line) => !line.startsWith('look up'))).toEqual([
      'send "Hello", key-1',
    ]);
  });
});
