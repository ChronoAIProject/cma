import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { unavailableClient } from '../../api/client';
import { fileBase64, type AgentFilesClient } from '../../api/agentFiles';
import { AgentSidePanel } from '../AgentSidePanel';

function fixture() {
  const files: AgentFilesClient = {
    list: vi.fn(async () => [
      { path: 'draft.txt', name: 'draft.txt', kind: 'file' as const, size_bytes: 5, hidden: false },
    ]),
    read: vi.fn(async () => ({
      path: 'draft.txt',
      size_bytes: 5,
      sha256: 'a'.repeat(64),
      content_base64: fileBase64(new TextEncoder().encode('hello')),
    })),
    write: vi.fn(),
    remove: vi.fn(),
    download: vi.fn(),
  };
  const client = { ...unavailableClient, files };
  const view = (active = true, agentId = 'agent-one') => (
    <CmaClientProvider client={client}>
      <AgentSidePanel
        agentId={agentId}
        shared={false}
        panel={active ? 'files' : undefined}
        onClose={vi.fn()}
        onAccessChanged={vi.fn()}
      />
    </CmaClientProvider>
  );
  return { files, view, ...render(view()) };
}

it('removes previews and cancels requests immediately when the panel becomes inactive', async () => {
  const { files, view, rerender } = fixture();
  let readSignal: AbortSignal | undefined;
  vi.mocked(files.read).mockImplementation((_id, _path, options) => {
    readSignal = options?.signal;
    return new Promise(() => {});
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  expect(readSignal?.aborted).toBe(false);
  rerender(view(false));
  expect(screen.queryByRole('complementary', { name: 'Agent computer' })).not.toBeInTheDocument();
  expect(readSignal?.aborted).toBe(true);
});

it('clears old previews and cancels requests immediately when the Agent changes', async () => {
  const { files, view, rerender } = fixture();
  let readSignal: AbortSignal | undefined;
  vi.mocked(files.read).mockImplementation((_id, _path, options) => {
    readSignal = options?.signal;
    return new Promise(() => {});
  });
  await userEvent.click(await screen.findByRole('button', { name: 'draft.txt' }));
  rerender(view(true, 'agent-two'));
  expect(readSignal?.aborted).toBe(true);
  expect(screen.queryByRole('textbox', { name: 'Contents of draft.txt' })).toBeNull();
  await screen.findByRole('button', { name: 'draft.txt' });
  expect(files.list).toHaveBeenLastCalledWith('agent-two', '', expect.any(Object));
});
