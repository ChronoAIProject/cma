import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import type { ConnectionReport } from '../connections/client';
import { deferred } from '../data/testing/deferred.test-support';
import { tabStorage } from '../state/persisted';
import { useAgentController } from './controller';
import { harness } from './transport/controller.fixture';
import { useMessageSending } from './useMessageSending';

beforeEach(() => tabStorage().clear());

const verified: ConnectionReport = {
  owner: 'alice',
  ready: true,
  checked_at: '2026-09-16T00:00:00Z',
  services: [],
};

const CHANGED = 'Your message wasn’t sent, because you changed it. Send it again when it is ready.';
const NOT_SENT = 'Your message wasn’t sent. Please try again.';

/** A press whose settings are still being saved. */
async function pressed(fromBox = true) {
  const h = harness();
  const settings = deferred<boolean>();
  const view = renderHook(
    ({ suspended }) => {
      const controller = useAgentController(h.client, 'agt_1', { viewerId: 'alice', suspended });
      const sending = useMessageSending({
        controller,
        beforeSend: () => settings.promise,
        connection: { verified, takePrepared: () => undefined },
        connections: { checkAndRun: vi.fn(), cancelFor: vi.fn() },
        agentId: 'agt_1',
        viewerId: 'alice',
        readOnly: suspended,
      });
      return { controller, sending };
    },
    { initialProps: { suspended: false } },
  );
  const allowed = () => view.result.current.controller.inputAvailability.allowed;
  await waitFor(() => expect(allowed()).toBe(true));
  const box = { text: 'Pressed before' };
  const pressText = (text: string) => {
    const saved = vi.fn(() => void (box.text = ''));
    const press = { fromBox, current: () => !fromBox || box.text === text, saved };
    let taken!: Promise<boolean>;
    act(() => {
      taken = view.result.current.sending.send({ text, press });
    });
    return { press, taken };
  };
  const { press, taken } = pressText(box.text);
  expect(view.result.current.sending.preparing).toBe(true);
  return {
    ...{ h, box, press, allowed, pressText },
    waiting: () => view.result.current.sending.waiting,
    write(text: string) {
      box.text = text;
      act(() => view.result.current.sending.waiting.onTextChange());
    },
    withdraw: () => view.rerender({ suspended: true }),
    async giveBack() {
      view.rerender({ suspended: false });
      await waitFor(() => expect(allowed()).toBe(true));
    },
    async settingsSaved() {
      await act(async () => settings.resolve(true));
      return taken;
    },
  };
}

it('sends nothing if access is gone when the settings are saved, and says so', async () => {
  const { h, box, press, withdraw, giveBack, settingsSaved, waiting } = await pressed();
  withdraw();
  expect(await settingsSaved()).toBe(false);
  await giveBack();
  expect(waiting()).toMatchObject({ text: undefined, notSent: NOT_SENT });
  expect(press.saved).not.toHaveBeenCalled();
  expect(box.text).toBe('Pressed before');
  expect(h.post).not.toHaveBeenCalled();
});

it('sends what was pressed before access was gone if access and the text are there again', async () => {
  const { h, press, withdraw, giveBack, settingsSaved, waiting } = await pressed();
  withdraw();
  await giveBack();
  expect(await settingsSaved()).toBe(true);
  expect(waiting().notSent).toBeUndefined();
  expect(press.saved).toHaveBeenCalledOnce();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
});

it('sends nothing if the text has changed since the press', async () => {
  const { h, box, press, withdraw, giveBack, settingsSaved } = await pressed();
  withdraw();
  await giveBack();
  box.text = 'Something else';
  expect(await settingsSaved()).toBe(false);
  expect(press.saved).not.toHaveBeenCalled();
  expect(h.post).not.toHaveBeenCalled();
});

it('ends the press as soon as the text is changed, says so, and takes the next one', async () => {
  const { h, press, pressText, settingsSaved, waiting, write } = await pressed();
  expect(waiting().text).toBe('in-box');
  write('Written after');
  expect(waiting()).toMatchObject({ text: undefined, notSent: CHANGED });
  const next = pressText('Written after');
  expect(waiting()).toMatchObject({ text: 'in-box', notSent: undefined });
  expect(await settingsSaved()).toBe(false);
  expect(await next.taken).toBe(true);
  expect(press.saved).not.toHaveBeenCalled();
  expect(next.press.saved).toHaveBeenCalledOnce();
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  expect(JSON.stringify(h.post.mock.calls)).toContain('Written after');
});

it('goes on with a message from beside the box while another text is written there', async () => {
  const { h, settingsSaved, waiting, write } = await pressed(false);
  write('Written after');
  expect(waiting()).toMatchObject({ text: 'elsewhere', notSent: undefined });
  expect(await settingsSaved()).toBe(true);
  await waitFor(() => expect(h.post).toHaveBeenCalledOnce());
  expect(JSON.stringify(h.post.mock.calls)).toContain('Pressed before');
});
