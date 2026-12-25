import { describe, expect, it } from 'vitest';
import { answerLost, describeRows, idle, inputRows, rowFiles, stages } from './inputRows.fixture';
import type { Stage } from './inputSituations.fixture';

describeRows('messages');

it('has a file for every group', () => {
  expect(rowFiles).toEqual(
    Object.keys(inputRows).map((group) => `./inputRows.${group}.ui.test.tsx`),
  );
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
