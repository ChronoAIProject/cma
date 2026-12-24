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

/** A press whose settings are still being saved. */
async function pressed() {
  const h = harness();
  const settings = deferred<boolean>();
  const view = renderHook(
    ({ suspended }) => {
      const controller = useAgentController(h.client, 'agt_1', { viewerId: 'alice', suspended });
      const sending = useMessageSending({
        controller,
        beforeSend: () => settings.promise,
        connection: { verified, takePrepared: () => undefined },
        connections: { checkAndRun: vi.fn() },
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
  const press = {
    current: () => box.text === 'Pressed before',
    saved: vi.fn(() => void (box.text = '')),
  };
  let taken!: Promise<boolean>;
  act(() => {
    taken = view.result.current.sending.send({ text: box.text, press });
  });
  expect(view.result.current.sending.preparing).toBe(true);
  return {
    ...{ h, box, press, allowed },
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

it('sends nothing if access is gone when the settings are saved', async () => {
  const { h, box, press, withdraw, giveBack, settingsSaved } = await pressed();
  withdraw();
  expect(await settingsSaved()).toBe(false);
  await giveBack();
  expect(press.saved).not.toHaveBeenCalled();
  expect(box.text).toBe('Pressed before');
  expect(h.post).not.toHaveBeenCalled();
});

it('sends what was pressed before access was gone if access and the text are there again', async () => {
  const { h, press, withdraw, giveBack, settingsSaved } = await pressed();
  withdraw();
  await giveBack();
  expect(await settingsSaved()).toBe(true);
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
