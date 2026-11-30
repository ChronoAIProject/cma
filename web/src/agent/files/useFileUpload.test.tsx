import { act, renderHook } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { AgentFileError, type AgentFilesClient } from '../../api/agentFiles';
import { useFileUpload } from './useFileUpload';

beforeEach(() => sessionStorage.clear());

function fixture() {
  const write = vi.fn<AgentFilesClient['write']>();
  const client: AgentFilesClient = {
    write,
    list: vi.fn(),
    read: vi.fn(),
    download: vi.fn(),
    remove: vi.fn(),
  };
  const mount = () => renderHook(() => useFileUpload(client, 'agent', 'owner'));
  return { write, mount };
}

function upload(hook: ReturnType<ReturnType<typeof fixture>['mount']>, name: string) {
  return hook.result.current.upload(
    [new File(['synthetic file'], name)],
    'uploads',
    new AbortController().signal,
    async () => true,
  );
}

async function loseResponse(
  write: ReturnType<typeof fixture>['write'],
  hook: ReturnType<ReturnType<typeof fixture>['mount']>,
  name: string,
) {
  write.mockRejectedValueOnce(new TypeError('Lost response'));
  await act(async () => {
    await expect(upload(hook, name)).rejects.toThrow('Lost response');
  });
  const recovery = hook.result.current.recovery;
  expect(recovery).toMatchObject({ directory: 'uploads' });
  return recovery!;
}

it.each(['success', 'refusal'] as const)(
  'retains the first uncertain upload in the same directory after another file sees %s',
  async (outcome) => {
    const { write, mount } = fixture();
    const hook = mount();
    const first = await loseResponse(write, hook, 'first.txt');
    if (outcome === 'success') write.mockResolvedValueOnce({ path: 'uploads/second.txt' });
    else write.mockRejectedValueOnce(new AgentFileError('File already exists', 409));
    await act(async () => {
      const operation = upload(hook, 'second.txt');
      if (outcome === 'success') await operation;
      else await expect(operation).rejects.toThrow('File already exists');
    });
    const inPanel = hook.result.current.recovery;
    hook.unmount();
    const restored = mount();
    expect(restored.result.current.recovery).toEqual(first);
    expect(inPanel).toEqual(first);
    expect(write.mock.calls.map(([, input]) => input.path)).toEqual([
      'uploads/first.txt',
      'uploads/second.txt',
    ]);
  },
);

it('dismisses only the selected uncertain attempt in the same directory', async () => {
  const { write, mount } = fixture();
  const hook = mount();
  const first = await loseResponse(write, hook, 'first.txt');
  const second = await loseResponse(write, hook, 'second.txt');
  expect(second.id).not.toBe(first.id);
  hook.unmount();

  const restored = mount();
  expect(restored.result.current.recovery).toEqual(second);
  act(() => restored.result.current.dismissRecovery(second.id));
  expect(restored.result.current.recovery).toEqual(first);
  restored.unmount();
  const remaining = mount();
  expect(remaining.result.current.recovery).toEqual(first);
  act(() => remaining.result.current.dismissRecovery(first.id));
  expect(remaining.result.current.recovery).toBeUndefined();
  remaining.unmount();
  expect(mount().result.current.recovery).toBeUndefined();
  expect(write).toHaveBeenCalledTimes(2);
});
