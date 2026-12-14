import { fireEvent, screen, within } from '@testing-library/react';

export function connectForm() {
  const heading = within(screen.getByRole('main')).getByRole('heading', {
    name: 'Connect a source',
  });
  const form = heading.closest('form');
  if (!form) throw new Error('Connect a source must be inside the channel setup form');
  return form;
}

export function channelName() {
  return within(connectForm()).getByRole('textbox', { name: 'Channel name' });
}

export async function openChannelWizard() {
  const workspace = await screen.findByRole('region', { name: 'Channel workspace' });
  fireEvent.click(within(workspace).getByRole('button', { name: 'New channel' }));
  return connectForm();
}

export async function openChannelDraft(value: string) {
  const form = await openChannelWizard();
  const editor = within(form).getByRole('textbox', { name: 'Channel name' });
  fireEvent.change(editor, { target: { value } });
  return editor;
}

export const telegramRelayCapabilities = {
  relay_authoring: {
    platforms: [
      {
        id: 'telegram',
        label: 'Telegram',
        verification_modes: [{ id: 'native_event', writes_enabled: true }],
      },
    ],
  },
};
