import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { agentClient } from '../../test/agent';
import { available, environment, files, panel } from '../AgentSidePanel.availability.fixture';

it.each([undefined, false, true])(
  'passes the environment rename flag %s through the real side panel while Files is writable',
  async (fileRename) => {
    const file = {
      path: 'notes.txt',
      name: 'notes.txt',
      kind: 'file' as const,
      hidden: false,
      size_bytes: 5,
    };
    const client = {
      ...files(async () => ({ ...environment, files: available, file_rename: fileRename })),
      list: vi.fn(async () => [file]),
      read: vi.fn(async () => ({
        path: file.path,
        size_bytes: 5,
        sha256: 'a'.repeat(64),
        content_base64: 'aGVsbG8=',
      })),
      rename: vi.fn(),
    };
    render(panel(agentClient({ files: client })));
    fireEvent.click(await screen.findByRole('button', { name: 'notes.txt' }));
    await screen.findByRole('textbox', { name: 'Contents of notes.txt' });
    for (const name of ['Download file', 'Delete file', 'Copy path', 'Reload file', 'Save']) {
      expect(screen.getByRole('button', { name })).toBeVisible();
    }
    if (fileRename) {
      fireEvent.click(screen.getByRole('button', { name: 'Rename file' }));
      expect(screen.getByRole('textbox', { name: 'New file name' })).toHaveFocus();
    } else {
      expect(screen.queryByRole('button', { name: 'Rename file' })).toBeNull();
      fireEvent.contextMenu(screen.getByRole('button', { name: 'notes.txt' }));
      expect(screen.queryByRole('menu')).toBeNull();
    }
    expect(client.rename).not.toHaveBeenCalled();
  },
);
