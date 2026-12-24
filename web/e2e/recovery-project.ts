import { test as base, type Page } from '@playwright/test';

export interface RecoveryOptions {
  /** The served bundle repeats a lost Stop itself. Otherwise the person presses a button. */
  automatic: boolean;
}

/** The project says which bundle is served, so that both run the same registered cases. */
export const test = base.extend<object, RecoveryOptions>({
  automatic: [false, { option: true, scope: 'worker' }],
});

export const stop = (page: Page) =>
  page.getByRole('button', { name: 'Stop response', exact: true });
/** The label from the press until the response has ended. */
export const stopping = (page: Page) =>
  page.getByRole('button', { name: 'Stopping response', exact: true });
/** An accepted Stop is only looked up, so this button never sends one. */
export const checkStop = (page: Page) =>
  page.getByRole('button', { name: 'Check status', exact: true });
export const retryStop = (page: Page) =>
  page.getByRole('button', { name: 'Try stopping again', exact: true });
export const recoverMessage = (page: Page) =>
  page
    .getByRole('region', { name: 'Message status' })
    .getByRole('button', { name: 'Try again', exact: true });
export const input = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true });
export const send = (page: Page) => page.getByRole('button', { name: 'Send message', exact: true });
