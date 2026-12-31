import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import {
  channelInput,
  chooseStudioSource,
  nextStudioStep,
  enterChannelField as change,
} from './fields.test-support';
import { channel } from './NativeLarkSourceFields.fixtures';
import { renderInRouter as render } from '../../test/router';

const unload = () => {
  const event = new Event('beforeunload', { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
};
afterEach(() => vi.unstubAllGlobals());

it('retains separate producer drafts and secrets across type switches without sending inactive fields', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response(JSON.stringify(channel)));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio onDone={vi.fn()} denied={vi.fn()} />);
  chooseStudioSource('Telegram', 'Relay');
  change('NyxID issuer', 'https://relay.example.test');
  change('Signing key ID', 'draft-signing-id');
  change('NyxID channel key', 'unsent-relay-value');
  chooseStudioSource('Telegram', 'Direct');
  change('Bot ID', '123456');
  change('Telegram bot token', 'synthetic-bot-value');
  chooseStudioSource('Telegram', 'Relay');
  expect(channelInput('NyxID issuer')).toHaveValue('https://relay.example.test');
  expect(channelInput('Signing key ID')).toHaveValue('draft-signing-id');
  expect(channelInput('NyxID channel key')).toHaveValue('unsent-relay-value');
  chooseStudioSource('Telegram', 'Direct');
  expect(channelInput('Bot ID')).toHaveValue('123456');
  expect(channelInput('Telegram bot token')).toHaveValue('synthetic-bot-value');
  change('Channel name', 'Recovery channel');
  nextStudioStep();
  change('Model', 'gpt-fixture');
  change('Provider agent key', 'synthetic-provider-value');
  nextStudioStep();
  const form = screen.getByRole('button', { name: 'Create channel' }).closest('form')!;
  await act(async () => fireEvent.submit(form));
  expect(fetcher).toHaveBeenCalledOnce();
  const sent = JSON.parse(fetcher.mock.calls[0]![1].body);
  expect(sent.sources[0]).toMatchObject({ type: 'telegram', bot_id: '123456' });
  expect(sent.sources[0]).not.toHaveProperty('issuer');
  expect(sent.credentials).not.toHaveProperty('channel_key');
});

it('warns before reload only after edits, suspends the warning while inactive, and detaches on unmount', () => {
  const view = render(<ChannelStudio active onDone={vi.fn()} denied={vi.fn()} />);
  expect(unload()).toBe(false);
  chooseStudioSource('Telegram', 'Relay');
  change('NyxID channel key', 'synthetic-private-draft');
  expect(unload()).toBe(true);
  expect(screen.getByLabelText('NyxID channel key')).toHaveValue('synthetic-private-draft');
  expect(localStorage.length).toBe(0);
  expect(sessionStorage.length).toBe(0);
  view.rerender(<ChannelStudio active={false} onDone={vi.fn()} denied={vi.fn()} />);
  expect(unload()).toBe(false);
  view.rerender(<ChannelStudio active onDone={vi.fn()} denied={vi.fn()} />);
  expect(unload()).toBe(true);
  view.unmount();
  expect(unload()).toBe(false);
});

it('suspends the reload warning while inactive during a pending write and reports pending state', async () => {
  const fetcher = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('Unconfirmed transport'))
    .mockResolvedValueOnce(new Response(JSON.stringify(channel)));
  vi.stubGlobal('fetch', fetcher);
  const onPendingChange = vi.fn();
  const view = render(
    <ChannelStudio active onPendingChange={onPendingChange} onDone={vi.fn()} denied={vi.fn()} />,
  );
  chooseStudioSource('Telegram', 'Direct');
  change('Channel name', 'Pending toggle');
  change('Bot ID', '123');
  nextStudioStep();
  change('Model', 'gpt-fixture');
  change('Provider agent key', 'synthetic-provider-value');
  nextStudioStep();
  fireEvent.submit(screen.getByRole('button', { name: 'Create channel' }).closest('form')!);
  await screen.findByText('Unconfirmed transport');
  expect(onPendingChange).toHaveBeenLastCalledWith(true);
  expect(unload()).toBe(true);
  view.rerender(
    <ChannelStudio
      active={false}
      onPendingChange={onPendingChange}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );
  expect(unload()).toBe(false);
  view.rerender(
    <ChannelStudio active onPendingChange={onPendingChange} onDone={vi.fn()} denied={vi.fn()} />,
  );
  expect(unload()).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
  await waitFor(() => expect(screen.getByText('Changes saved.')).toBeInTheDocument());
  await waitFor(() => expect(onPendingChange).toHaveBeenLastCalledWith(false));
  expect(unload()).toBe(false);
});

it('clears a rejected editable error when the producer type changes', async () => {
  const fetcher = vi.fn().mockResolvedValue(
    new Response(JSON.stringify({ detail: '/sources/0/bot_id: Invalid bot identity' }), {
      status: 400,
    }),
  );
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio onDone={vi.fn()} denied={vi.fn()} />);
  chooseStudioSource('Telegram', 'Direct');
  change('Channel name', 'Recovery channel');
  change('Bot ID', '123');
  nextStudioStep();
  change('Model', 'gpt-fixture');
  change('Provider agent key', 'synthetic-provider-value');
  nextStudioStep();
  fireEvent.submit(screen.getByRole('button', { name: 'Create channel' }).closest('form')!);
  const error = await screen.findByRole('button', { name: /Invalid bot identity/ });
  fireEvent.click(error);
  chooseStudioSource('Telegram', 'Relay');
  expect(screen.queryByText('Invalid bot identity')).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledOnce();
});

it('keeps unknown-write errors and the original request through edits and retry, and removes the reload warning after success', async () => {
  const fetcher = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('Unconfirmed transport'))
    .mockResolvedValueOnce(new Response(JSON.stringify(channel)));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio onDone={vi.fn()} denied={vi.fn()} />);
  chooseStudioSource('Telegram', 'Direct');
  change('Channel name', 'Recovery channel');
  change('Bot ID', '123');
  nextStudioStep();
  change('Model', 'gpt-fixture');
  change('Provider agent key', 'synthetic-provider-value');
  nextStudioStep();
  fireEvent.submit(screen.getByRole('button', { name: 'Create channel' }).closest('form')!);
  await screen.findByText('Unconfirmed transport');
  expect(screen.getByRole('button', { name: 'Back' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Create channel' })).toBeDisabled();
  expect(unload()).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
  await waitFor(() => expect(screen.getByText('Changes saved.')).toBeInTheDocument());
  expect(fetcher.mock.calls[1]![0]).toBe(fetcher.mock.calls[0]![0]);
  for (const key of ['method', 'body', 'headers'])
    expect(fetcher.mock.calls[1]![1][key]).toEqual(fetcher.mock.calls[0]![1][key]);
  await waitFor(() => expect(unload()).toBe(false));
});

it('clears the rejected field validity and description after correction', async () => {
  const fetcher = vi.fn().mockResolvedValue(
    new Response(JSON.stringify({ detail: '/sources/0/bot_id: Check bot identity.' }), {
      status: 400,
    }),
  );
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio onDone={vi.fn()} denied={vi.fn()} />);
  chooseStudioSource('Telegram', 'Direct');
  change('Channel name', 'Recovery channel');
  change('Bot ID', '123');
  nextStudioStep();
  change('Model', 'gpt-fixture');
  change('Provider agent key', 'synthetic-provider-value');
  nextStudioStep();
  fireEvent.submit(screen.getByRole('button', { name: 'Create channel' }).closest('form')!);
  fireEvent.click(await screen.findByRole('button', { name: /Check bot identity\./ }));
  expect(screen.getByLabelText('Bot ID')).toBeInvalid();
  change('Bot ID', '456');
  const field = screen.getByLabelText('Bot ID');
  expect(field).toBeValid();
  expect(screen.queryByText('Check bot identity.')).not.toBeInTheDocument();
  expect(field).not.toHaveAccessibleDescription(/Check bot identity/);
  for (const id of (field.getAttribute('aria-describedby') ?? '').split(/\s+/).filter(Boolean))
    expect(document.getElementById(id)).not.toBeNull();
});
