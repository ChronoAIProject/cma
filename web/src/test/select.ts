import { screen, within } from '@testing-library/react';
import type { UserEvent } from '@testing-library/user-event';

function optionRole(trigger: HTMLElement) {
  return trigger.getAttribute('aria-haspopup') === 'listbox' ? 'option' : 'menuitemradio';
}

async function dropdownList(trigger: HTMLElement, name: RegExp | string) {
  const role = optionRole(trigger) === 'option' ? 'listbox' : 'menu';
  return screen.findByRole(role, { name });
}

/** Open the named dropdown and choose an option by its label. */
export async function chooseOption(
  user: UserEvent,
  dropdown: RegExp | string,
  option: RegExp | string,
): Promise<void> {
  const trigger = screen.getByRole('button', { name: dropdown });
  await user.click(trigger);
  await user.click(await screen.findByRole(optionRole(trigger), { name: option }));
}

/** What the named dropdown currently reads. */
export function chosenOption(dropdown: RegExp | string): string {
  return screen.getByRole('button', { name: dropdown }).textContent ?? '';
}

/** The options the named dropdown offers, once opened. */
export async function openedOptions(
  user: UserEvent,
  dropdown: RegExp | string,
): Promise<readonly string[]> {
  const trigger = screen.getByRole('button', { name: dropdown });
  await user.click(trigger);
  const list = await dropdownList(trigger, dropdown);
  return within(list)
    .getAllByRole(optionRole(trigger))
    .map((option) => option.textContent ?? '');
}

/** Select the exact value through the shared menu's stable option identity. */
export async function chooseOptionValue(
  user: UserEvent,
  trigger: HTMLElement,
  value: string,
): Promise<void> {
  await user.click(trigger);
  const menu = await dropdownList(trigger, trigger.getAttribute('aria-label') ?? '');
  const option = within(menu)
    .getAllByRole(optionRole(trigger))
    .find((item) => item.dataset.id === value);
  if (option === undefined) throw new Error(`Picker option unavailable: ${value}`);
  await user.click(option);
}

/** Expand the persistent sidebar filter disclosure without toggling an already open panel. */
export async function expandNavigationFilters(user: UserEvent): Promise<void> {
  const trigger = await screen.findByRole('button', { name: 'Filter' });
  if (trigger.getAttribute('aria-expanded') !== 'true') await user.click(trigger);
}
