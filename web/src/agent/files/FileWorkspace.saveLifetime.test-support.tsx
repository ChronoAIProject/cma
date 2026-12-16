import { fireEvent, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useLayoutEffect, type ComponentProps } from 'react';
import { expect, vi } from 'vitest';
import { fileBase64, type AgentFilesClient } from '../../api/agentFiles';
import { unavailableClient } from '../../api/client';
import { QueryAuthorityEpoch, QueryIdentityReady } from '../../data/queryIdentity';
import { FileSaveProvider, useFileSaveOwner } from '../../data/agentFiles/save';
import { CmaClientProvider } from '../../api/context';
import { deferred } from '../../data/testing/deferred.test-support';
import { renderWithQueryClient } from '../../test/query';
import { ToastRegion } from '../../ui/ToastRegion';
import { AgentSidePanel, type AgentPanel } from '../AgentSidePanel';
import type { SandboxResourceAvailability } from '../sandboxInput';

export const file = {
  path: 'notes.txt',
  name: 'notes.txt',
  kind: 'file',
  size_bytes: 8,
  hidden: false,
} as const;
export const digest = 'a'.repeat(64);
export const savedDigest = 'b'.repeat(64);
export const checking: SandboxResourceAvailability = {
  state: 'checking',
  notice: 'Checking Sandbox resources.',
};
export const encode = (text: string) => fileBase64(new TextEncoder().encode(text));
export const content = (text: string, sha256: string, path: string = file.path) => ({
  path,
  sha256,
  size_bytes: text.length,
  content_base64: encode(text),
});
export const editor = () => screen.findByRole('textbox', { name: 'Contents of notes.txt' });
export const save = () => screen.getByRole('button', { name: /^Save$/ });
export const select = async () =>
  userEvent.click(await screen.findByRole('button', { name: 'notes.txt' }));

export async function fixture(
  availability?: SandboxResourceAvailability,
  readEnvironment?: AgentFilesClient['environment'],
  readSharedAccess?: () => ComponentProps<typeof AgentSidePanel>['sharedAccess'],
) {
  const pending = deferred<Awaited<ReturnType<AgentFilesClient['write']>>>();
  const read = vi.fn<AgentFilesClient['read']>(async () => content('original', digest));
  const list = vi.fn<AgentFilesClient['list']>(async () => [file]);
  const write = vi.fn<AgentFilesClient['write']>(() => pending.promise);
  const remove = vi.fn<AgentFilesClient['remove']>(async () => {});
  const files: AgentFilesClient = {
    environment: readEnvironment,
    list,
    read,
    write,
    remove,
    download: vi.fn(),
  };
  const client = { ...unavailableClient, files };
  let saveOwner: ReturnType<typeof useFileSaveOwner>;
  function ObserveSaveOwner() {
    const owner = useFileSaveOwner();
    useLayoutEffect(() => {
      saveOwner = owner;
    }, [owner]);
    return null;
  }
  const view = (
    panel: AgentPanel | 'home',
    viewerId = 'owner',
    epoch = 0,
    ready = true,
    resourceAvailability = availability,
  ) => (
    <CmaClientProvider client={client}>
      <ToastRegion />
      <QueryAuthorityEpoch value={epoch}>
        <QueryIdentityReady value={ready}>
          <FileSaveProvider client={files}>
            <ObserveSaveOwner />
            {panel === 'home' ? (
              <main>Home</main>
            ) : (
              <AgentSidePanel
                agentId="agent-one"
                viewerId={viewerId}
                shared={readSharedAccess !== undefined}
                sharedAccess={readSharedAccess?.()}
                panel={panel}
                resourceAvailability={resourceAvailability}
                onClose={() => {}}
                onAccessChanged={() => {}}
              />
            )}
          </FileSaveProvider>
        </QueryIdentityReady>
      </QueryAuthorityEpoch>
    </CmaClientProvider>
  );
  const { rerender } = renderWithQueryClient(view('files'));
  await select();
  fireEvent.change(await editor(), { target: { value: 'edited' } });
  fireEvent.click(save());
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  return {
    pending,
    write,
    read,
    list,
    remove,
    saveRecord: () => saveOwner?.records.values().next().value,
    show: (...args: Parameters<typeof view>) => rerender(view(...args)),
  };
}

export const receipt = { path: file.path, size_bytes: 6, sha256: savedDigest };
