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
