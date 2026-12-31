import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import type { AuthState } from '../auth/types';
import { QueryIdentityProvider, ReadRuntimeProvider } from '../data/QueryIdentityProvider';
import { bindAuthRuntime, createReadRuntime } from '../data/readRuntime';
import { deferred } from '../data/testing/deferred.test-support';
import { useSettingsEditor, type SettingsEditorAdapter } from './useSettingsEditor';

const account: AuthState = {
  status: 'authenticated',
  user: { id: 'owner', handle: 'owner', capabilities: [], visitor: false },
};
type Settings = { mode: string; model: string };
const defaults = { mode: 'autonomous', model: 'original' };
afterEach(() => vi.restoreAllMocks());

it.each(['focus', 'visibilitychange'])(
  'merges a healthy foreground settings read on %s without writing the local edits',
  async (event) => {
    const runtime = createReadRuntime();
    const provider = {
      current: vi.fn().mockResolvedValue(account),
      signIn: vi.fn(),
      signOut: vi.fn(),
    };
    bindAuthRuntime(provider, runtime);
    const update = vi.fn();
    const check = deferred<Settings>();
    const load = vi.fn().mockResolvedValueOnce(defaults).mockReturnValueOnce(check.promise);
    const clock = vi.spyOn(Date, 'now').mockReturnValue(Date.now());
    const adapter: SettingsEditorAdapter<Settings, Settings, Settings> = {
      resource: { source: load, agentId: 'agent', viewerId: 'owner', operation: 'settings' },
      proposal: (view) => view,
      update,
      body: (_view, proposal) => proposal,
      equal: (a, b) => a.model === b.model && a.mode === b.mode,
      pending: () => false,
      mergeFields: ['mode', 'model'],
    };
    function Editor() {
      const editor = useSettingsEditor(adapter, load);
      return (
        <>
          <label>
            Model
            <input
              value={editor.proposal?.model ?? ''}
              onChange={(event) => editor.edit({ ...editor.proposal!, model: event.target.value })}
            />
          </label>
          <output>{editor.proposal?.mode}</output>
        </>
      );
    }
    render(
      <ReadRuntimeProvider runtime={runtime}>
        <AuthContextProvider tabCleanup={tabCleanup} provider={provider}>
          <QueryIdentityProvider epoch={1}>
            <Editor />
          </QueryIdentityProvider>
        </AuthContextProvider>
      </ReadRuntimeProvider>,
    );
    const model = screen.getByRole('textbox', { name: 'Model' });
    await waitFor(() => expect(model).toHaveValue(defaults.model));
    clock.mockReturnValue(Date.now() + 1000);
    const visibility = vi.spyOn(document, 'visibilityState', 'get');
    if (event === 'visibilitychange') {
      visibility.mockReturnValue('hidden');
      await act(async () => fireEvent(document, new Event(event, { bubbles: true })));
      expect(load).toHaveBeenCalledOnce();
    }
    visibility.mockReturnValue('visible');
    await act(async () =>
      fireEvent(
        event === 'focus' ? window : document,
        new Event(event, { bubbles: event === 'visibilitychange' }),
      ),
    );
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    fireEvent.change(model, { target: { value: 'local edit' } });
    fireEvent.change(model, { target: { value: defaults.model } });
    await act(async () => check.resolve({ mode: 'guarded', model: 'server update' }));
    expect(screen.getByText('guarded')).toBeVisible();
    expect(model).toHaveValue(defaults.model);
    expect(load).toHaveBeenCalledTimes(2);
    expect(update).not.toHaveBeenCalled();
  },
);
