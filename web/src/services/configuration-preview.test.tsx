import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { teamChannel } from '../../build/fixtures/eventGateway';
import { ChannelEditor } from './ChannelEditor';
import { NodeInspector } from './NodeInspector';
import { fixtureProfile } from './channelForm/model.fixtures';
import type { EditorSection } from './channelForm/model';
import { initialRouting } from './studio/contracts/routing';

function renderEditor(section: EditorSection) {
  const channel = {
    ...teamChannel,
    definition: {
      ...teamChannel.definition,
      profile: fixtureProfile('fixture-owner'),
      routing: { ...initialRouting(), max_targets: 2 },
    },
  };
  render(
    <ChannelEditor
      channel={channel}
      section={section}
      denied={vi.fn()}
      onDone={vi.fn()}
      renderEditor={(fields, previewDraft) => (
        <NodeInspector
          channel={channel}
          selection={section}
          id="preview"
          previewDraft={previewDraft}
        >
          {fields}
        </NodeInspector>
      )}
    />,
  );
}

it('shows the routing limit edited through the drawer controls', () => {
  renderEditor({ kind: 'channel' });
  fireEvent.click(screen.getByRole('tab', { name: 'Agent & Replies' }));
  fireEvent.change(screen.getByLabelText('Maximum consumers per event'), {
    target: { value: '3' },
  });
  fireEvent.click(screen.getByRole('tab', { name: 'Advanced / JSON' }));

  const saved = screen.getByRole('region', { name: 'Saved JSON' });
  const draft = screen.getByRole('region', { name: 'Draft routing JSON' });
  expect(JSON.parse(saved.querySelector('pre')!.textContent!)).toHaveProperty(
    'routing.max_targets',
    2,
  );
  expect(JSON.parse(draft.querySelector('pre')!.textContent!)).toHaveProperty('max_targets', 3);
});

it('shows a credential-only draft and copies only its redacted preview', async () => {
  const user = userEvent.setup();
  renderEditor({ kind: 'consumer', id: 'default' });
  const credential = 'synthetic-replacement-value';
  fireEvent.change(screen.getByLabelText('Provider agent key', { exact: true }), {
    target: { value: credential },
  });
  await user.click(screen.getByRole('tab', { name: 'Advanced / JSON' }));

  const saved = screen.getByRole('region', { name: 'Saved JSON' });
  const draft = screen.getByRole('region', { name: 'Draft JSON' });
  const displayed = draft.querySelector('pre')!.textContent!;
  expect(JSON.parse(displayed)).toHaveProperty('credentials', '[redacted]');
  expect(saved).not.toHaveTextContent('[redacted]');
  expect(draft).not.toHaveTextContent(credential);
  await user.click(within(draft).getByRole('button', { name: 'Copy redacted JSON' }));
  expect(await navigator.clipboard.readText()).toBe(displayed);
});
