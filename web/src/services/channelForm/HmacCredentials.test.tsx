import { chooseStudioSource, enterStudioAgent, nextStudioStep } from './fields.test-support';
import { fixtureProfile } from './model.fixtures';
import { useState } from 'react';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import { CredentialsFields } from '../studio/CredentialFields';
import { type Fields } from './model';

const secret = btoa('synthetic signing material');
const group = (name: string) => within(screen.getByRole('group', { name }));
const enter = (label: string, value: string, scope: ReturnType<typeof within> = screen) =>
  fireEvent.change(scope.getByLabelText(label), { target: { value } });
const choose = (label: string, option: string, scope: ReturnType<typeof within> = screen) => {
  fireEvent.click(scope.getByLabelText(label, { selector: 'button' }));
  const listbox = within(screen.getByRole('listbox', { name: label }));
  fireEvent.click(listbox.getByRole('option', { name: option }));
};
const addCredential = (key = 'events', value = secret, row = 1) => {
  fireEvent.click(screen.getByRole('button', { name: 'Add HMAC credential' }));
  const credential = group(`HMAC credential ${row}`);
  enter(`HMAC ${row} key ID`, key, credential);
  enter(`HMAC ${row} secret`, value, credential);
};
const addWebhookDestination = (index: number, url: string, keyId: string) => {
  fireEvent.click(group('Replies').getByRole('button', { name: 'Add reply destination' }));
  const destination = group(`Reply destination ${index}`);
  choose(`Destination ${index} type`, 'Result webhook', destination);
  enter(`Destination ${index} URL`, url, destination);
  enter(`Destination ${index} HMAC key ID`, keyId, destination);
};

function fixture(): Channel {
  return {
    channel_id: 'synthetic-channel',
    record_id: 'synthetic-record',
    version: 2,
    provider: { slug: 'cma_codex', level: 'l3' },
    definition: {
      name: 'Synthetic events',
      schema_version: 1,
      profile: fixtureProfile('synthetic-owner'),
      provider: { slug: 'cma_codex' },
      sources: [{ type: 'custom', auth: { type: 'hmac', key_id: 'events' } }],
      partition: { version: 1, key: 'event_subject' },
      reply: { auto_final: true, ack_after_ms: 1500, sinks: [{ type: 'sync' }] },
    },
    endpoints: { custom_event_url: '', nyxid_callback_url: '' },
  };
}

function startCreate(fetcher = vi.fn()) {
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio ownerSubject="synthetic-owner" onDone={vi.fn()} denied={vi.fn()} />);
  enter('Channel name', 'Synthetic events');
  chooseStudioSource('Custom webhook');
  enter('HMAC key ID', 'events');
  return fetcher;
}

function completeConnect() {
  nextStudioStep();
  enter('Model', 'gpt-fixture');
  enter('Provider agent key', 'synthetic-provider');
}

function submitCreate() {
  nextStudioStep();
  fireEvent.click(screen.getByRole('button', { name: 'Create channel' }));
}

function followIssue(name: RegExp) {
  fireEvent.click(screen.getByRole('button', { name }));
}

afterEach(() => vi.unstubAllGlobals());

it('shows initial HMAC setup directly without edit-only replacement semantics (#3196)', () => {
  startCreate();
  expect(screen.getByText(/Set the initial HMAC credentials/)).toBeVisible();
  expect(screen.queryByLabelText('Replace HMAC credentials')).not.toBeInTheDocument();
  expect(screen.queryByText(/replaces the whole HMAC key list/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Add HMAC credential' })).toBeVisible();
});

it('keeps saved credentials unless replacement is explicitly selected (#3196)', async () => {
  const fetcher = vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture())));
  vi.stubGlobal('fetch', fetcher);
  render(
    <ChannelStudio
      channel={fixture()}
      section={{ kind: 'producer', index: 0 }}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );
  expect(screen.getByLabelText('Replace HMAC credentials')).not.toBeChecked();
  expect(screen.queryByRole('button', { name: 'Add HMAC credential' })).not.toBeInTheDocument();
  enter('Prompt template', 'Summarize the event.');
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body)).not.toHaveProperty('credentials');
  await screen.findByText('Changes saved.');
  fireEvent.click(screen.getByLabelText('Replace HMAC credentials'));
  expect(screen.getByText(/replaces the whole HMAC key list/)).toBeVisible();
  addCredential();
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  expect(JSON.parse(fetcher.mock.calls[1]![1].body).credentials).toEqual({
    hmac_secrets: [{ key_id: 'events', secret }],
  });
});

it('blocks an invalid secret inline before any create request and clears its error when fixed (#3198)', async () => {
  const fetcher = startCreate(vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture()))));
  addCredential('events', 'not base64!');
  const input = screen.getByLabelText('HMAC 1 secret');
  expect(input).toHaveAttribute('type', 'password');
  expect(input).toBeInvalid();
  expect(input).toHaveAccessibleDescription(/standard base64.*required padding/i);
  nextStudioStep();
  followIssue(/HMAC 1 secret.*base64/i);
  expect(input).toHaveFocus();
  expect(fetcher).not.toHaveBeenCalled();
  expect(screen.queryByText(/\/credentials\/hmac_secrets/)).not.toBeInTheDocument();
  enter('HMAC 1 secret', secret);
  expect(input).toBeValid();
  completeConnect();
  submitCreate();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).credentials.hmac_secrets).toEqual([
    { key_id: 'events', secret },
  ]);
});

it('validates source-to-credential references as IDs and rows change (#3201)', async () => {
  const fetcher = startCreate(vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture()))));
  addCredential('different');
  const sourceId = screen.getByLabelText('HMAC key ID');
  expect(sourceId).toBeInvalid();
  expect(sourceId).toHaveAccessibleDescription(/exact key ID/);
  nextStudioStep();
  followIssue(/HMAC key ID.*exact key ID/);
  expect(sourceId).toHaveFocus();
  expect(fetcher).not.toHaveBeenCalled();
  enter('HMAC 1 key ID', 'events');
  expect(sourceId).toBeValid();
  fireEvent.click(screen.getByRole('button', { name: 'Remove credential 1' }));
  expect(sourceId).toBeInvalid();
  addCredential();
  expect(sourceId).toBeValid();
  completeConnect();
  submitCreate();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
});

it('removes HMAC-only controls and omits their draft after choosing agent-key auth (#3197)', async () => {
  const fetcher = startCreate(vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture()))));
  addCredential('events', 'invalid hidden draft');
  choose('Authentication method', 'NyxID agent key');
  expect(screen.queryByLabelText('HMAC 1 secret')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Add HMAC credential' })).not.toBeInTheDocument();
  completeConnect();
  submitCreate();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  const body = JSON.parse(fetcher.mock.calls[0]![1].body);
  expect(body.sources[0].auth).toEqual({ type: 'nyxid_key', key_hashes: [] });
  expect(body.credentials).toEqual({ agent_key: 'synthetic-provider' });
});

it('associates a backend HMAC refusal with its field without showing a JSON pointer (#3198)', async () => {
  const fetcher = startCreate(
    vi
      .fn()
      .mockResolvedValue(
        new Response(
          JSON.stringify({ detail: '/credentials/hmac_secrets/0/secret: must be base64' }),
          { status: 400 },
        ),
      ),
  );
  addCredential();
  completeConnect();
  submitCreate();
  const heading = await screen.findByRole('heading', {
    name: 'Review these issues before creating the channel',
  });
  const alert = heading.closest('section')!;
  expect(alert).toHaveTextContent('HMAC 1 secret');
  expect(alert).toHaveTextContent('must be base64');
  expect(alert).not.toHaveTextContent('/credentials/');
  expect(alert).not.toHaveTextContent(secret);
  followIssue(/HMAC 1 secret.*must be base64/);
  expect(screen.getByLabelText('HMAC 1 secret')).toHaveFocus();
  expect(fetcher).toHaveBeenCalledOnce();
});

it('keeps uncertain HMAC submission bytes frozen for an explicit retry', async () => {
  const fetcher = startCreate(
    vi
      .fn()
      .mockRejectedValueOnce(new TypeError('Synthetic connection interruption'))
      .mockResolvedValueOnce(new Response(JSON.stringify(fixture()))),
  );
  addCredential();
  completeConnect();
  submitCreate();
  await screen.findByRole('button', { name: 'Retry same request' });
  expect(screen.getByRole('button', { name: 'Back' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Create channel' })).toBeDisabled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
  await screen.findByText('Changes saved.');
  expect(fetcher).toHaveBeenCalledTimes(2);
  expect(fetcher.mock.calls[1]![1].body).toBe(fetcher.mock.calls[0]![1].body);
  expect(fetcher.mock.calls[1]![1].headers).toEqual(fetcher.mock.calls[0]![1].headers);
});

it('marks both duplicate credential IDs inline and clears them after correction', () => {
  function Harness() {
    const [value, setValue] = useState<Fields>({
      hmac_secrets: [
        { key_id: 'events', secret },
        { key_id: 'events', secret },
      ],
    });
    return (
      <CredentialsFields
        title="Producer credentials"
        value={value}
        onChange={setValue}
        keys={[]}
        create
        hmac
      />
    );
  }
  render(<Harness />);
  expect(screen.getByLabelText('HMAC 1 key ID')).toBeInvalid();
  expect(screen.getByLabelText('HMAC 2 key ID')).toBeInvalid();
  enter('HMAC 2 key ID', 'other');
  expect(screen.getByLabelText('HMAC 1 key ID')).toBeValid();
  expect(screen.getByLabelText('HMAC 2 key ID')).toBeValid();
});

it('validates result webhook HMAC key IDs for missing, matching, renamed, and removed credentials (#4755)', async () => {
  const secondSecret = btoa('second synthetic signing material');
  const fetcher = startCreate(vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture()))));
  addCredential('events', secret, 1);
  completeConnect();
  addWebhookDestination(2, 'https://example.test/result', 'missing-key');

  const destinationId = screen.getByLabelText('Destination 2 HMAC key ID');
  expect(destinationId).toBeInvalid();
  expect(destinationId).toHaveAttribute('aria-invalid', 'true');
  expect(destinationId).toHaveAccessibleDescription(
    /Use the exact key ID from your HMAC credentials\./,
  );
  expect(destinationId).toHaveAccessibleDescription(
    /Add an HMAC credential with this exact key ID, or choose an ID from the supplied credentials\./,
  );
  expect(document.body.textContent).not.toContain(secret);

  nextStudioStep();
  followIssue(/Destination 2 HMAC key ID.*exact key ID/);
  expect(destinationId).toHaveFocus();
  expect(fetcher).not.toHaveBeenCalled();

  addCredential('missing-key', secondSecret, 2);
  expect(destinationId).toBeValid();
  expect(destinationId).not.toHaveAttribute('aria-invalid');
  expect(document.body.textContent).not.toContain(secondSecret);

  enter('HMAC 2 key ID', 'renamed-key');
  expect(destinationId).toBeInvalid();
  expect(destinationId).toHaveAttribute('aria-invalid', 'true');

  enter('Destination 2 HMAC key ID', 'renamed-key');
  expect(destinationId).toBeValid();
  expect(destinationId).not.toHaveAttribute('aria-invalid');

  fireEvent.click(screen.getByRole('button', { name: 'Remove credential 2' }));
  expect(destinationId).toBeInvalid();
  expect(destinationId).toHaveAttribute('aria-invalid', 'true');

  enter('Destination 2 HMAC key ID', 'events');
  expect(destinationId).toBeValid();

  submitCreate();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  const body = JSON.parse(fetcher.mock.calls[0]![1].body);
  expect(body.reply.sinks[1]).toEqual({
    type: 'result_webhook',
    url: 'https://example.test/result',
    hmac_key_id: 'events',
  });
  expect(body.credentials.hmac_secrets).toEqual([{ key_id: 'events', secret }]);
});

it('validates multiple result webhook destinations independently alongside a producer (#4755)', async () => {
  const secondSecret = btoa('destination three signing material');
  const fetcher = startCreate(vi.fn().mockResolvedValue(new Response(JSON.stringify(fixture()))));
  addCredential('events', secret, 1);
  completeConnect();
  addWebhookDestination(2, 'https://example.test/first', 'events');
  addWebhookDestination(3, 'https://example.test/second', 'missing-third');

  const destination2 = screen.getByLabelText('Destination 2 HMAC key ID');
  const destination3 = screen.getByLabelText('Destination 3 HMAC key ID');
  expect(destination2).toBeValid();
  expect(destination3).toBeInvalid();
  expect(destination3).toHaveAttribute('aria-invalid', 'true');

  nextStudioStep();
  followIssue(/Destination 3 HMAC key ID.*exact key ID/);
  expect(destination3).toHaveFocus();
  expect(fetcher).not.toHaveBeenCalled();

  addCredential('missing-third', secondSecret, 2);
  expect(destination3).toBeValid();

  submitCreate();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body).credentials.hmac_secrets).toEqual([
    { key_id: 'events', secret },
    { key_id: 'missing-third', secret: secondSecret },
  ]);
});

it('preserves saved result webhook references in edit mode unless replacing HMAC credentials (#4755)', async () => {
  const saved: Channel = {
    ...fixture(),
    definition: {
      ...fixture().definition,
      reply: {
        auto_final: true,
        ack_after_ms: 1500,
        sinks: [
          {
            type: 'result_webhook',
            url: 'https://example.test/result',
            hmac_key_id: 'retained-webhook',
          },
        ],
      },
    },
  };
  const fetcher = vi.fn().mockImplementation(async () => new Response(JSON.stringify(saved)));
  vi.stubGlobal('fetch', fetcher);
  render(
    <ChannelStudio
      channel={saved}
      section={{ kind: 'channel' }}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );

  const destinationId = screen.getByLabelText('Destination 1 HMAC key ID');
  expect(destinationId).toHaveValue('retained-webhook');
  expect(destinationId).toBeValid();
  expect(destinationId).not.toHaveAttribute('aria-invalid');

  enter('Channel name', 'Updated channel');
  fireEvent.click(screen.getByRole('button', { name: 'Save configuration' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body)).not.toHaveProperty('credentials');
  await screen.findByText('Changes saved.');

  const replaceToggle = screen.getByLabelText('Replace HMAC credentials');
  fireEvent.click(replaceToggle);
  expect(destinationId).toBeInvalid();
  expect(destinationId).toHaveAttribute('aria-invalid', 'true');
  expect(destinationId).toHaveAccessibleDescription(/exact key ID/);

  fireEvent.click(replaceToggle);
  expect(destinationId).toBeValid();
  expect(destinationId).not.toHaveAttribute('aria-invalid');

  fireEvent.click(replaceToggle);
  addCredential('events', secret, 1);
  expect(destinationId).toBeInvalid();
  addCredential('retained-webhook', secret, 2);
  expect(destinationId).toBeValid();

  fireEvent.click(screen.getByRole('button', { name: 'Save configuration' }));
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  expect(JSON.parse(fetcher.mock.calls[1]![1].body).credentials).toEqual({
    hmac_secrets: [
      { key_id: 'events', secret },
      { key_id: 'retained-webhook', secret },
    ],
  });
});

it('associates a backend result webhook HMAC refusal with its destination field without pointers or secrets (#4755)', async () => {
  const fetcher = startCreate(
    vi
      .fn()
      .mockResolvedValue(
        new Response(
          JSON.stringify({ detail: '/reply/sinks/1/hmac_key_id: unknown HMAC key ID' }),
          { status: 400 },
        ),
      ),
  );
  addCredential('events', secret, 1);
  completeConnect();
  addWebhookDestination(2, 'https://example.test/result', 'events');
  submitCreate();

  const heading = await screen.findByRole('heading', {
    name: 'Review these issues before creating the channel',
  });
  const alert = heading.closest('section')!;
  expect(alert).toHaveTextContent('Destination 2 HMAC key ID');
  expect(alert).toHaveTextContent('unknown HMAC key ID');
  expect(alert).not.toHaveTextContent('/reply/sinks/');
  expect(alert).not.toHaveTextContent(secret);
  followIssue(/Destination 2 HMAC key ID.*unknown HMAC key ID/);
  expect(screen.getByLabelText('Destination 2 HMAC key ID')).toHaveFocus();
  expect(fetcher).toHaveBeenCalledOnce();
});

it('requires supplied HMAC credentials for a result webhook even without a custom HMAC producer (#4755)', () => {
  render(<ChannelStudio ownerSubject="synthetic-owner" onDone={vi.fn()} denied={vi.fn()} />);
  enterStudioAgent();
  addWebhookDestination(2, 'https://example.test/result', 'webhook-only');

  expect(
    screen.getByText(
      /Each HMAC producer and result webhook destination must use one of these key IDs\./,
    ),
  ).toBeVisible();
  const destinationId = screen.getByLabelText('Destination 2 HMAC key ID');
  expect(destinationId).toBeInvalid();
  expect(destinationId).toHaveAttribute('aria-invalid', 'true');
  expect(destinationId).toHaveAccessibleDescription(/exact key ID/);

  addCredential('webhook-only', secret, 1);
  expect(destinationId).toBeValid();
  expect(destinationId).not.toHaveAttribute('aria-invalid');
});

it('blocks replacing HMAC credentials from the producer tab when a saved result webhook key is omitted (#4755)', async () => {
  const saved: Channel = {
    ...fixture(),
    definition: {
      ...fixture().definition,
      reply: {
        auto_final: true,
        ack_after_ms: 1500,
        sinks: [
          {
            type: 'result_webhook',
            url: 'https://example.test/result',
            hmac_key_id: 'retained-webhook',
          },
        ],
      },
    },
  };
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  render(
    <ChannelStudio
      channel={saved}
      section={{ kind: 'producer', index: 0 }}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByLabelText('Replace HMAC credentials'));
  addCredential('events', secret, 1);
  fireEvent.click(screen.getByRole('button', { name: 'Save producer' }));

  const alert = await screen.findByRole('alert');
  expect(alert).toHaveTextContent('Destination 1 HMAC key ID');
  expect(alert).toHaveTextContent(/exact key ID/);
  expect(alert).not.toHaveTextContent('/reply/sinks/');
  expect(alert).not.toHaveTextContent(secret);
  expect(fetcher).not.toHaveBeenCalled();
});
