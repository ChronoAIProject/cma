import { act, fireEvent, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { deferred } from '../data/testing/deferred.test-support';
import { refusal } from './live/inputService.fixture';
import { openStage, type Stage } from './live/inputSituations.fixture';

const text = 'First question';

let stage: Stage | undefined;
beforeEach(() => sessionStorage.clear());
afterEach(() => {
  stage?.close();
  stage = undefined;
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const box = () => screen.getByRole('textbox', { name: 'Message' });
const reason = () =>
  within(screen.getByRole('region', { name: 'Message status' })).getByRole('article');

/** The button was pressed, and the server has not answered yet. */
async function sent(withKeyboard: boolean) {
  const page = await openStage();
  stage = page;
  const heard = deferred<Response>();
  page.service.answers.push({ admitted: false, heard: heard.promise });
  await page.type(text);
  const button = screen.getByRole('button', { name: 'Send message' });
  button.focus();
  const focusVisible = vi.spyOn(button, 'matches').mockReturnValue(withKeyboard);
  await page.submit();
  focusVisible.mockRestore();
  if (document.activeElement === button) {
    // A browser takes the focus from a button that is disabled. Here it has to be enabled for that.
    button.toggleAttribute('disabled', false);
    button.blur();
    button.toggleAttribute('disabled', true);
  }
  expect(box()).toHaveValue('');
  return async () => {
    await act(async () => heard.resolve(refusal(422, 'invalid_response_input')));
    await page.settle();
    expect(reason()).toHaveTextContent('Not sent');
    expect(box()).toHaveValue(text);
  };
}

it('puts whoever sent with the keyboard in front of the reason why it was refused', async () => {
  const refused = await sent(true);
  expect(box()).toHaveFocus();
  await refused();
  expect(reason()).toHaveFocus();
});

it('does the same after a click, without opening the keyboard of a phone before', async () => {
  const refused = await sent(false);
  expect(document.body).toHaveFocus();
  await refused();
  expect(reason()).toHaveFocus();
});

it('leaves a person alone who uses the message box again', async () => {
  const refused = await sent(true);
  fireEvent.keyDown(box(), { key: 'ArrowUp' });
  await refused();
  expect(box()).toHaveFocus();
});
