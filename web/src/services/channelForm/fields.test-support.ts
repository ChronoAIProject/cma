import { fireEvent, within } from '@testing-library/react';

export function channelInput(label: string, root: HTMLElement = document.body) {
  // Follow the explicit label association without scanning the retained editor's controls.
  const element = within(root).getByText(label, { selector: 'label', exact: true });
  const input = element instanceof HTMLLabelElement ? element.control : null;
  if (
    !(input instanceof HTMLInputElement || input instanceof HTMLTextAreaElement) ||
    !root.contains(input)
  ) {
    throw new Error(`Missing text control for "${label}"`);
  }
  return input;
}

export function enterChannelField(label: string, value: string, root?: HTMLElement) {
  fireEvent.change(channelInput(label, root), { target: { value } });
}

export function chooseStudioSource(platform: string, method?: string) {
  fireEvent.click(within(document.body).getByRole('radio', { name: platform }));
  if (!method) return;
  fireEvent.click(within(document.body).getByRole('radio', { name: method }));
}

export function nextStudioStep() {
  fireEvent.click(within(document.body).getByRole('button', { name: 'Next' }));
}

export function enterStudioAgent(name = 'Fixture channel') {
  chooseStudioSource('Telegram', 'Direct');
  enterChannelField('Channel name', name);
  enterChannelField('Bot ID', '123456');
  nextStudioStep();
}

export function enterStudioRelay(name: string, root?: HTMLElement) {
  chooseStudioSource('Telegram', 'Relay');
  enterChannelField('Channel name', name, root);
  enterChannelField('NyxID issuer', 'https://nyx.example', root);
  enterChannelField('Signing key ID', 'fixture-kid', root);
  enterChannelField('Route IDs 1', 'fixture-route', root);
}
