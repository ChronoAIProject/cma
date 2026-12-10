import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { FileExplorer } from './FileExplorer';
import {
  AgentFileError,
  fileBase64,
  type AgentFileEntry,
  type AgentFilesClient,
} from '../../api/agentFiles';

const hello: AgentFileEntry = {
  path: 'project/hello.txt',
  name: 'hello.txt',
  kind: 'file',
  size_bytes: 5,
  hidden: false,
};
const other: AgentFileEntry = {
  path: 'project/other.txt',
  name: 'other.txt',
  kind: 'file',
  size_bytes: 5,
  hidden: false,
};
const encode = (text: string) => fileBase64(new TextEncoder().encode(text));
const helloContent = {
  path: hello.path,
  size_bytes: 5,
  sha256: 'a'.repeat(64),
  content_base64: encode('hello'),
};
const otherContent = {
  path: other.path,
  size_bytes: 5,
  sha256: 'c'.repeat(64),
  content_base64: encode('other'),
};

function makeClient(overrides: Partial<AgentFilesClient> = {}): AgentFilesClient {
  return {
    list: vi.fn(async () => [hello, other]),
    read: vi.fn(async (_id, path) => (path === other.path ? otherContent : helloContent)),
    download: vi.fn(async () => new Blob(['hello'])),
    write: vi.fn(async (_id, input) => ({
      path: input.path,
      size_bytes: 5,
      sha256: 'b'.repeat(64),
    })),
    remove: vi.fn(async () => {}),
    ...overrides,
  };
}

const MUTATION_BUTTONS = [
  'New file',
  'New folder',
  'Upload',
  'Save',
  'Delete file',
  'Delete folder',
] as const;

it('blocks all mutations and dismisses an open create form when a mid-session list fails as runtime unavailable', async () => {
  let unavailable = false;
  const client = makeClient({
    list: vi.fn(async () => {
      if (unavailable)
        throw new AgentFileError('The Agent runtime is not ready.', 409, 'file_runtime_not_ready');
      return [hello, other];
    }),
  });
  render(
    <FileExplorer
      client={client}
      agentId="agent-one"
      initialDirectory="project"
      readOnly={false}
      onClose={vi.fn()}
    />,
  );
  await userEvent.click(await screen.findByRole('button', { name: 'hello.txt' }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of hello.txt' });
  fireEvent.change(editor, { target: { value: 'unsaved draft' } });
  for (const label of MUTATION_BUTTONS)
    expect(screen.getByRole('button', { name: label })).toBeEnabled();

  await userEvent.click(screen.getByRole('button', { name: 'New file' }));
  await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  // Open create form cleanly on a clean editor and verify mid-session runtime unavailability dismisses it.
  fireEvent.change(editor, { target: { value: 'hello' } });
  await userEvent.click(screen.getByRole('button', { name: 'New file' }));
  await userEvent.type(screen.getByRole('textbox', { name: 'File name' }), 'pending.txt');
  expect(screen.getByRole('button', { name: /^Create$/ })).toBeEnabled();
  fireEvent.change(editor, { target: { value: 'kept draft' } });

  unavailable = true;
  await userEvent.click(screen.getByRole('button', { name: 'Refresh files' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('The Agent runtime is not ready.');
  expect(screen.getByText('Runtime unavailable')).toBeVisible();
  expect(screen.queryByRole('textbox', { name: 'File name' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /^Create$/ })).not.toBeInTheDocument();
  for (const label of MUTATION_BUTTONS)
    expect(screen.queryByRole('button', { name: label })).not.toBeInTheDocument();
  expect(editor).toHaveAttribute('readonly');
  expect(editor).toHaveValue('kept draft');
  fireEvent.keyDown(editor, { key: 's', ctrlKey: true });
  expect(client.write).not.toHaveBeenCalled();
  expect(screen.getByRole('button', { name: 'Refresh files' })).toBeEnabled();

  // Refresh while still unavailable keeps every mutation blocked.
  await userEvent.click(screen.getByRole('button', { name: 'Refresh files' }));
  expect(screen.getByText('Runtime unavailable')).toBeVisible();
  for (const label of MUTATION_BUTTONS)
    expect(screen.queryByRole('button', { name: label })).not.toBeInTheDocument();

  unavailable = false;
  await userEvent.click(screen.getByRole('button', { name: 'Refresh files' }));
  await screen.findByRole('button', { name: 'New file' });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.queryByText('Runtime unavailable')).not.toBeInTheDocument();
  expect(editor).not.toHaveAttribute('readonly');
  expect(editor).toHaveValue('kept draft');
  for (const label of MUTATION_BUTTONS)
    expect(screen.getByRole('button', { name: label })).toBeEnabled();
});

it('blocks every mutation entry point after a runtime-unavailable read failure until retry succeeds', async () => {
  let readUnavailable = true;
  const client = makeClient({
    read: vi.fn(async (_id, path) => {
      if (readUnavailable)
        throw new AgentFileError(
          'Files could not be accessed. Try again.',
          409,
          'file_runtime_not_ready',
        );
      return path === other.path ? otherContent : helloContent;
    }),
  });
  render(
    <FileExplorer
      client={client}
      agentId="agent-one"
      initialDirectory="project"
      readOnly={false}
      onClose={vi.fn()}
    />,
  );
  await userEvent.click(await screen.findByRole('button', { name: 'hello.txt' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('The Agent runtime is not ready.');
  expect(screen.getByText('Runtime unavailable')).toBeVisible();
  expect(screen.queryByText('View only')).not.toBeInTheDocument();
  for (const label of MUTATION_BUTTONS)
    expect(screen.queryByRole('button', { name: label })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Refresh files' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Retry preview' })).toBeEnabled();

  readUnavailable = false;
  await userEvent.click(screen.getByRole('button', { name: 'Retry preview' }));
  const editor = await screen.findByRole('textbox', { name: 'Contents of hello.txt' });
  expect(editor).toHaveValue('hello');
  expect(editor).not.toHaveAttribute('readonly');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(screen.queryByText('Runtime unavailable')).not.toBeInTheDocument();
  for (const label of ['New file', 'New folder', 'Upload', 'Delete file', 'Delete folder'])
    expect(screen.getByRole('button', { name: label })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  fireEvent.change(editor, { target: { value: 'changed' } });
  expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
});

it('dismisses a pending delete confirmation if the runtime becomes unavailable', async () => {
  let unavailable = false;
  const client = makeClient({
    list: vi.fn(async () => {
      if (unavailable)
        throw new AgentFileError(
          'Filesystem access is temporarily unavailable.',
          503,
          'file_unavailable',
        );
      return [hello];
    }),
  });
  render(
    <FileExplorer
      client={client}
      agentId="agent-one"
      initialDirectory="project"
      readOnly={false}
      onClose={vi.fn()}
    />,
  );
  await screen.findByRole('button', { name: 'hello.txt' });
  await userEvent.click(screen.getByRole('button', { name: 'Delete folder' }));
  expect(screen.getByRole('button', { name: 'Confirm' })).toBeEnabled();

  unavailable = true;
  await userEvent.click(screen.getByRole('button', { name: 'Refresh files' }));
  expect(await screen.findByText('Runtime unavailable')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Confirm' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Delete folder' })).not.toBeInTheDocument();
  expect(client.remove).not.toHaveBeenCalled();
});

it.each([
  ['view-only', true, undefined, 'View only', true],
  [
    'permission-denied',
    false,
    new AgentFileError('Access denied.', 403),
    'Access unavailable',
    false,
  ],
  [
    'resource-not-found',
    false,
    new AgentFileError('Agent not found.', 404, 'resource_not_found'),
    'Access unavailable',
    false,
  ],
  [
    'runtime-unsupported',
    false,
    new AgentFileError('Unsupported runtime.', 409, 'file_runtime_unsupported'),
    'Runtime unavailable',
    true,
  ],
] as const)(
  'retains a distinct user-facing explanation for %s state',
  async (_name, readOnly, error, label, refreshEnabled) => {
    const client = makeClient(
      error
        ? {
            list: vi.fn().mockRejectedValue(error),
          }
        : {},
    );
    render(
      <FileExplorer
        client={client}
        agentId="agent-one"
        initialDirectory="project"
        readOnly={readOnly}
        onClose={vi.fn()}
      />,
    );
    expect(await screen.findByText(label)).toBeVisible();
    for (const otherLabel of ['View only', 'Access unavailable', 'Runtime unavailable'])
      if (otherLabel !== label) expect(screen.queryByText(otherLabel)).not.toBeInTheDocument();
    const refresh = screen.getByRole('button', { name: 'Refresh files' });
    if (refreshEnabled) expect(refresh).toBeEnabled();
    else expect(refresh).toBeDisabled();
    for (const button of MUTATION_BUTTONS)
      expect(screen.queryByRole('button', { name: button })).not.toBeInTheDocument();
  },
);
