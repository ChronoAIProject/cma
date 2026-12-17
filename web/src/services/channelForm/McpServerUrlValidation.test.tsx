import { enterChannelField, enterStudioAgent, nextStudioStep } from './fields.test-support';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { fixtureProfile } from './model.fixtures';
import {
  maxMcpServerUrlBytes,
  mcpServerUrlError,
  mcpServerUrlErrorMessage,
  mcpServerUrlLengthErrorMessage,
} from '../studio/contracts/profile';

const exactMaxLengthUrl =
  'https://tools.example/' + 'x'.repeat(maxMcpServerUrlBytes - 'https://tools.example/'.length);
const overMaxLengthUrl = `${exactMaxLengthUrl}x`;

const validMcpServerUrls = [
  'https://tools.example',
  'https://tools.example/',
  'https://tools.example/mcp',
  'https://tools.example:8443/mcp?v=1#frag',
  'https://sub.domain.example.com/v1/sse',
  'https://192.0.2.10/mcp',
  'https://127.0.0.1:8443/mcp',
  'https://[::1]/mcp',
  'https://[::1]:8443/mcp?a=1#b',
  'https://[2001:db8::1]/mcp',
  'https://localhost/mcp',
  'https://münchen.example/mcp',
  exactMaxLengthUrl,
] as const;

const invalidMcpServerUrls = [
  '',
  '   ',
  'https://',
  'https:///',
  'https:///path',
  'https://?query=1',
  'https://#frag',
  'https://   ',
  'https:// /path',
  'https://user@',
  'https://user:pass@',
  'https://user@/path',
  'https://@',
  'https://@tools.example/mcp',
  'https://:443',
  'https://:443/path',
  'http://',
  'http://tools.example',
  'http://tools.example/mcp',
  'http://localhost:8080/mcp',
  'HTTPS://tools.example/mcp',
  'ftp://tools.example/mcp',
  'javascript:alert(1)',
  'tools.example/mcp',
  '/mcp',
  ' https://tools.example/mcp',
  'https://tools.example/mcp ',
  'https://bad host/mcp',
  'https://tools.example/\tmcp',
  'https://\\tools.example/mcp',
  'https://tools.example\\mcp',
  'https://.',
  'https://..',
  'https://a..b/mcp',
  'https://.example.com/mcp',
  'https://*.example.com/mcp',
  'https://-bad.example/mcp',
  'https://[invalid]/mcp',
] as const;

function channelFixture(): Channel {
  return {
    channel_id: 'channel_fixture',
    record_id: 'record_fixture',
    version: 7,
    provider: { slug: 'cma', level: 'l3' },
    definition: {
      name: 'Existing channel',
      sources: [],
      profile: fixtureProfile('owner'),
      provider: { slug: 'cma', binding_id: 'binding_original' },
      reply: { ack_after_ms: 1500 },
      routing: {
        version: 1,
        default_consumer: { name: 'default' },
        consumers: [],
        rules: [],
        default_targets: ['default'],
        max_targets: 4,
        reply_label: 'auto',
      },
    },
    endpoints: {
      custom_event_url: 'https://example.test/events',
      nyxid_callback_url: 'https://example.test/callback',
    },
  };
}

afterEach(() => vi.unstubAllGlobals());

describe('mcpServerUrlError', () => {
  it.each(validMcpServerUrls)('accepts valid HTTPS MCP server URL %j', (value) => {
    expect(mcpServerUrlError(value)).toBeUndefined();
  });

  it.each([...invalidMcpServerUrls, undefined, null])(
    'rejects invalid MCP server URL %j',
    (value) => {
      expect(mcpServerUrlError(value)).toBe(mcpServerUrlErrorMessage);
    },
  );

  it('rejects URLs exceeding the 4,096-byte backend bound', () => {
    expect(mcpServerUrlError(overMaxLengthUrl)).toBe(mcpServerUrlLengthErrorMessage);
  });
});

it.each(['keyboard', 'pointer'])(
  'focuses Add MCP server after %s removal of the only server',
  async (method) => {
    const user = userEvent.setup();
    render(<ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
    enterStudioAgent();
    await user.click(screen.getByText('Advanced Agent tools and environment'));
    const add = screen.getByRole('button', { name: 'Add MCP server' });
    await user.click(add);
    const remove = screen.getByRole('button', { name: 'Remove server 1' });
    if (method === 'keyboard') {
      remove.focus();
      await user.keyboard('{Enter}');
    } else await user.click(remove);
    expect(remove).not.toBeInTheDocument();
    expect(add).toHaveFocus();
  },
);

describe('MCP server URL validation in ChannelStudio', () => {
  it('rejects bare https:// and malformed endpoints across recreated rows, and saves valid HTTPS endpoints', async () => {
    const channel = channelFixture();
    const fetcher = vi.fn().mockImplementation(async (_url, init) => {
      const body = JSON.parse(String(init?.body));
      return Response.json({
        ...channel,
        version: 8,
        definition: { ...channel.definition, ...body },
      });
    });
    vi.stubGlobal('fetch', fetcher);

    render(
      <ChannelStudio
        channel={channel}
        section={{ kind: 'consumer', id: 'default' }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />,
    );

    const save = screen.getByRole('button', { name: 'Save agent settings' });
    const form = save.closest('form')!;
    const servers = within(screen.getByRole('group', { name: 'MCP servers' }));
    const add = servers.getByRole('button', { name: 'Add MCP server' });
    expect(save).toBeEnabled();

    // First row: bare https:// and other malformed variants are rejected.
    fireEvent.click(add);
    const firstRow = within(servers.getByRole('group', { name: 'MCP server 1' }));
    const firstInput = firstRow.getByRole<HTMLInputElement>('textbox', { name: 'Server 1 URL' });
    expect(firstInput).toHaveAttribute('type', 'url');
    expect(firstInput).toHaveAttribute('required');
    expect(firstInput).toHaveAttribute('maxlength', String(maxMcpServerUrlBytes));
    expect(firstInput).toHaveAttribute('aria-invalid', 'true');
    expect(firstInput).toBeInvalid();
    expect(save).toBeDisabled();

    for (const invalid of [
      'https://',
      'http://',
      'http://tools.example/mcp',
      'https:///path',
      'https://   ',
      'https:// /path',
      'https://user@',
      'https://user:pass@',
      'https://bad host/mcp',
      'ftp://tools.example/mcp',
      '   ',
    ]) {
      fireEvent.change(firstInput, { target: { value: invalid } });
      expect(firstInput).toHaveAttribute('aria-invalid', 'true');
      expect(firstInput).toBeInvalid();
      expect(firstInput.validity.valid).toBe(false);
      expect(firstInput).toHaveAccessibleDescription(`Required. ${mcpServerUrlErrorMessage}`);
      expect(firstRow.getByText(mcpServerUrlErrorMessage)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(form);
      expect(fetcher).not.toHaveBeenCalled();
    }

    // Removing the invalid row restores Save, and recreating a fresh row rejects https:// again.
    fireEvent.click(firstRow.getByRole('button', { name: 'Remove server 1' }));
    expect(firstInput).not.toBeInTheDocument();
    expect(save).toBeEnabled();

    fireEvent.click(add);
    const recreatedRow = within(servers.getByRole('group', { name: 'MCP server 1' }));
    const recreated = recreatedRow.getByRole<HTMLInputElement>('textbox', { name: 'Server 1 URL' });
    fireEvent.change(recreated, { target: { value: 'https://' } });
    expect(recreated).toHaveAttribute('aria-invalid', 'true');
    expect(recreated).toBeInvalid();
    expect(save).toBeDisabled();

    for (const valid of [
      'https://tools.example',
      'https://tools.example:8443/mcp?v=1#frag',
      'https://192.0.2.10/mcp',
      'https://[::1]:8443/mcp',
    ]) {
      fireEvent.change(recreated, { target: { value: valid } });
      expect(recreated).not.toHaveAttribute('aria-invalid');
      expect(recreated).toBeValid();
      expect(recreated.validity.valid).toBe(true);
      expect(recreatedRow.queryByText(mcpServerUrlErrorMessage)).not.toBeInTheDocument();
      expect(save).toBeEnabled();
    }

    fireEvent.change(recreated, { target: { value: 'https://tools.example/mcp' } });
    await act(async () => fireEvent.click(save));
    expect(fetcher).toHaveBeenCalledOnce();
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      profile: {
        context: {
          mcp_servers: [{ url: 'https://tools.example/mcp', auth: { type: 'none' } }],
        },
      },
    });
    expect(screen.getByText('Changes saved.')).toBeVisible();
  });

  it('targets the specific invalid server URL when multiple MCP servers are present', async () => {
    const fetcher = vi.fn();
    vi.stubGlobal('fetch', fetcher);

    render(
      <ChannelStudio
        channel={channelFixture()}
        section={{ kind: 'consumer', id: 'default' }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />,
    );

    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save agent settings' });
    await user.click(screen.getByRole('button', { name: 'Add MCP server' }));
    await user.click(screen.getByRole('button', { name: 'Add MCP server' }));

    const server1 = screen.getByLabelText('Server 1 URL');
    const server2 = screen.getByLabelText('Server 2 URL');
    fireEvent.change(server1, { target: { value: 'https://one.example/mcp' } });
    fireEvent.change(server2, { target: { value: 'https://' } });

    expect(server1).toBeValid();
    expect(server1).not.toHaveAttribute('aria-invalid');
    expect(server2).toBeInvalid();
    expect(server2).toHaveAttribute('aria-invalid', 'true');
    expect(save).toBeDisabled();

    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();
    expect(server2).toHaveFocus();
    expect(screen.getByRole('alert')).toHaveTextContent(
      `Server 2 URL: ${mcpServerUrlErrorMessage}`,
    );
  });

  it('blocks the Agent step when a new channel has an invalid MCP server URL', async () => {
    const fetcher = vi.fn();
    vi.stubGlobal('fetch', fetcher);

    render(<ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);

    const user = userEvent.setup();
    enterStudioAgent();
    enterChannelField('Model', 'gpt-fixture');
    enterChannelField('Provider agent key', 'fixture-provider');
    await user.click(screen.getByText('Advanced Agent tools and environment'));

    await user.click(screen.getByRole('button', { name: 'Add MCP server' }));
    const urlInput = screen.getByLabelText('Server 1 URL');
    fireEvent.change(urlInput, { target: { value: 'https://' } });

    expect(urlInput).toHaveAttribute('aria-invalid', 'true');
    expect(urlInput).toBeInvalid();
    nextStudioStep();
    expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toHaveFocus();
    expect(fetcher).not.toHaveBeenCalled();

    fireEvent.change(urlInput, { target: { value: 'https://tools.example/mcp' } });
    expect(urlInput).toBeValid();
    nextStudioStep();
    expect(screen.getByRole('button', { name: 'Create channel' })).toBeEnabled();
  });

  it('keeps channel settings saves unblocked by an unsaved invalid MCP server URL draft', async () => {
    const channel = channelFixture();
    const view = (section: EditorSection) => (
      <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
    );
    const { rerender } = render(view({ kind: 'consumer', id: 'default' }));
    await userEvent.click(screen.getByRole('button', { name: 'Add MCP server' }));
    fireEvent.change(screen.getByLabelText('Server 1 URL'), { target: { value: 'https://' } });
    expect(screen.getByRole('button', { name: 'Save agent settings' })).toBeDisabled();

    rerender(view({ kind: 'channel' }));
    expect(screen.getByRole('button', { name: 'Save configuration' })).toBeEnabled();
  });
});
