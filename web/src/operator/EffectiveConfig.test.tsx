import { act, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, createClient } from '@cma/client';
import { parseEffectiveConfig } from '../api-client/admin/effective-config';
import { configSnapshot } from '../api-client/tests/effective-config.fixture';
import { chooseOptionValue } from '../test/select';
import { EffectiveConfig } from './EffectiveConfig';
import { Operations } from './Operations';
import { operatorClient, stored } from './testFixtures';

afterEach(() => window.history.replaceState(null, '', '/'));

describe('Effective configuration', () => {
  it('loads the direct startup snapshot before stored settings resolve', async () => {
    const client = operatorClient();
    let resolveSettings!: (value: typeof stored) => void;
    const pending = new Promise<typeof stored>((resolve) => {
      resolveSettings = resolve;
    });
    client.admin.readSettings.mockReturnValue(pending);
    client.admin.readEffectiveConfig.mockResolvedValue(
      parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
    );
    window.history.replaceState(
      null,
      '',
      '/operations?tab=settings&section=service-configuration&item=startup-snapshot',
    );
    render(<Operations client={client} capabilities={['configure_platform']} />);
    const table = await screen.findByRole('table', { name: 'Agent Manager settings' });
    expect(within(table).getByText('[REDACTED]')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Save settings' })).not.toBeInTheDocument();

    await act(async () => resolveSettings(stored));
    expect(screen.getByRole('table', { name: 'Agent Manager settings' })).toBe(table);
    expect(client.admin.readEffectiveConfig).toHaveBeenCalledTimes(1);
  });

  it.each([undefined, 'forbidden'])(
    'allows snapshot refresh when the legacy settings read fails with code %s',
    async (code) => {
      const client = operatorClient();
      client.admin.readSettings.mockRejectedValue(new ApiError(403, 'Settings unavailable', code));
      client.admin.readEffectiveConfig.mockResolvedValue(
        parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
      );
      window.history.replaceState(null, '', '/operations?tab=effective_config');
      render(<Operations client={client} capabilities={['configure_platform']} />);
      expect(await screen.findByRole('button', { name: 'Retry settings' })).toBeVisible();
      expect(await screen.findByRole('table', { name: 'Agent Manager settings' })).toBeVisible();
      await userEvent.click(screen.getByRole('button', { name: 'Refresh snapshot' }));
      await waitFor(() => expect(client.admin.readEffectiveConfig).toHaveBeenCalledTimes(2));
      expect(client.admin.readSettings).toHaveBeenCalledTimes(1);
      const snapshot = screen.getByRole('region', { name: 'Effective configuration' });
      expect(snapshot).not.toHaveTextContent('Settings unavailable');
      expect(screen.queryByText('Settings unavailable')).not.toBeInTheDocument();
      expect(
        screen.getByText('This account does not have permission for this operation.'),
      ).toBeVisible();
    },
  );

  it('only opens from Operations for a settings operator', async () => {
    const client = operatorClient();
    window.history.replaceState(null, '', '/operations?tab=effective_config');
    render(<Operations client={client} capabilities={['read_activity_log']} />);
    await screen.findByRole('region', { name: 'Operator activity' });
    expect(screen.queryByRole('tablist')).not.toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: 'Platform Settings' })).not.toBeInTheDocument();
    expect(client.admin.readEffectiveConfig).not.toHaveBeenCalled();
  });

  it.each([false, true])(
    'shows read-only Web build evidence when enabled is %s',
    async (enabled) => {
      vi.stubEnv('VITE_WEB_BUILD_CONFIGURATION_ENABLED', enabled ? 'true' : undefined);
      try {
        const client = operatorClient();
        client.admin.readEffectiveConfig.mockResolvedValue(
          parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
        );
        window.history.replaceState(null, '', '/operations?tab=effective_config');
        render(<Operations client={client} capabilities={['configure_platform']} />);
        await screen.findByText('EXAMPLE_LIMIT');
        const disclosure = screen.queryByText('Web build configuration', { selector: 'summary' });
        if (!enabled) {
          expect(disclosure).not.toBeInTheDocument();
          return;
        }
        expect(disclosure).toBeVisible();
        await userEvent.click(disclosure!);
        const table = screen.getByRole('table', { name: 'Web build values' });
        expect(
          within(table).getByRole('rowheader', { name: 'VITE_SAVED_DOCUMENT_EXPORT_ENABLED' }),
        ).toBeVisible();
        expect(screen.getByText('Deployment scope unverified')).toBeVisible();
        expect(client.admin.readEffectiveConfig).toHaveBeenCalledExactlyOnceWith(
          'agent-manager',
          expect.anything(),
        );
      } finally {
        vi.unstubAllEnvs();
      }
    },
  );

  it('moves focus to the Operations heading when only audit access remains', async () => {
    const client = operatorClient();
    client.admin.readEffectiveConfig.mockResolvedValue(
      parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager'),
    );
    window.history.replaceState(null, '', '/operations?tab=effective_config');
    const { rerender } = render(
      <Operations client={client} capabilities={['configure_platform', 'read_activity_log']} />,
    );
    await screen.findByText('EXAMPLE_LIMIT');
    screen.getByRole('button', { name: 'Refresh snapshot' }).focus();
    rerender(<Operations client={client} capabilities={['read_activity_log']} />);
    expect(screen.getByRole('heading', { name: 'Operations', level: 1 })).toHaveFocus();
    expect(screen.getByRole('region', { name: 'Operator activity' })).toBeVisible();
    expect(screen.queryByText('EXAMPLE_LIMIT')).not.toBeInTheDocument();
  });

  it('shows the available service independently from the missing one', async () => {
    const client = operatorClient();
    client.admin.readEffectiveConfig.mockImplementation(async (service) => {
      if (service === 'agent-manager') throw new ApiError(404, 'unavailable');
      return parseEffectiveConfig(configSnapshot(service), service);
    });
    render(<EffectiveConfig client={client} />);
    expect(
      await screen.findByText('Agent Manager startup snapshot is not available on this server.'),
    ).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    const refresh = screen.getByRole('button', { name: 'Refresh snapshot' });
    expect(refresh).toHaveAttribute('aria-disabled', 'true');
    await userEvent.click(refresh);
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'));
      window.dispatchEvent(new Event('online'));
    });
    expect(client.admin.readEffectiveConfig).toHaveBeenCalledTimes(1);

    const picker = screen.getByRole('button', { name: 'Configuration service' });
    await chooseOptionValue(userEvent.setup(), picker, 'event-gateway');
    const table = await screen.findByRole('table', { name: 'Event Gateway settings' });
    expect(within(table).getByText('false')).toBeVisible();
    expect(within(table).getByText('Default')).toBeVisible();
    expect(within(table).getByText('9007199254740993')).toBeVisible();
    expect(within(table).getByText('Standalone override')).toBeVisible();
    expect(within(table).getByText('[REDACTED]')).toBeVisible();
    await waitFor(() => expect(picker).toHaveFocus());
  });

  it('keeps keyboard focus on refresh and clears rows when access is refused', async () => {
    const client = operatorClient();
    const snapshot = parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager');
    let refuse!: (error: unknown) => void;
    client.admin.readEffectiveConfig.mockResolvedValueOnce(snapshot).mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          refuse = reject;
        }),
    );
    render(<EffectiveConfig client={client} />);
    await screen.findByText('EXAMPLE_FLAG');
    const refresh = screen.getByRole('button', { name: 'Refresh snapshot' });
    refresh.focus();
    const user = userEvent.setup();
    await user.keyboard('{Enter}');
    expect(refresh).toHaveFocus();
    expect(refresh).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByText('EXAMPLE_FLAG')).toBeVisible();

    await act(async () => refuse(new ApiError(403, 'synthetic detail')));
    expect(screen.getByRole('status')).toHaveTextContent('does not have permission');
    expect(screen.queryByText('EXAMPLE_FLAG')).not.toBeInTheDocument();
    expect(screen.queryByText('synthetic detail')).not.toBeInTheDocument();
    expect(refresh).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(client.admin.readEffectiveConfig).toHaveBeenCalledTimes(2);
  });

  it('ignores a previous service response after changing selection', async () => {
    const client = operatorClient();
    const snapshot = parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager');
    let finish!: (value: typeof snapshot) => void;
    client.admin.readEffectiveConfig.mockImplementation(async (service) => {
      if (service === 'agent-manager')
        return new Promise((resolve) => {
          finish = resolve;
        });
      return { ...snapshot, service, settings: [] };
    });
    render(<EffectiveConfig client={client} />);
    const previous = client.admin.readEffectiveConfig.mock.calls[0]?.[1]?.signal;
    await chooseOptionValue(
      userEvent.setup(),
      screen.getByRole('button', { name: 'Configuration service' }),
      'event-gateway',
    );
    await screen.findByText('No settings were reported in this snapshot.');
    expect(previous?.aborted).toBe(true);
    await act(async () => finish(snapshot));
    expect(screen.queryByText('EXAMPLE_FLAG')).not.toBeInTheDocument();
  });

  it('can recover a transient read failure with an explicit refresh', async () => {
    const client = operatorClient();
    const snapshot = parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager');
    client.admin.readEffectiveConfig
      .mockRejectedValueOnce(new ApiError(503, 'identity unavailable'))
      .mockResolvedValueOnce({ ...snapshot, hash_complete: false });
    render(<EffectiveConfig client={client} />);
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('Could not read'));
    await userEvent.click(screen.getByRole('button', { name: 'Refresh snapshot' }));
    expect(await screen.findByText('Snapshot coverage is incomplete.')).toBeVisible();
  });

  it.each([
    [
      'missing',
      503,
      { code: 'provider_unavailable', detail: 'effective_config_unavailable' },
      'startup snapshot is unavailable',
    ],
    [
      'identity failure',
      503,
      { code: 'provider_unavailable', detail: 'identity unavailable' },
      'Refresh to try again',
    ],
    [
      'generic failure',
      503,
      { title: 'effective_config_unavailable', code: 'provider_unavailable' },
      'Refresh to try again',
    ],
    ['unauthenticated', 401, { detail: 'Refused' }, 'does not have permission'],
    ['forbidden', 403, { detail: 'Refused' }, 'does not have permission'],
    ['old deployment', 404, { detail: 'Not found' }, 'not available on this server'],
  ])('handles an Event Gateway %s through the SDK', async (_, status, problem, message) => {
    const fetch = vi.fn(async (input: RequestInfo | URL) =>
      String(input).startsWith('/api/event-gateway/')
        ? Response.json(
            { type: 'about:blank', title: 'provider unavailable', status, ...problem },
            { status },
          )
        : Response.json(configSnapshot('agent-manager')),
    );
    render(<EffectiveConfig client={createClient({ fetch })} />);
    await screen.findByRole('table', { name: 'Agent Manager settings' });
    await chooseOptionValue(
      userEvent.setup(),
      screen.getByRole('button', { name: 'Configuration service' }),
      'event-gateway',
    );
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(message));
  });

  it('announces an empty snapshot through the existing live region', async () => {
    const client = operatorClient();
    const snapshot = parseEffectiveConfig(configSnapshot('agent-manager'), 'agent-manager');
    client.admin.readEffectiveConfig.mockResolvedValue({ ...snapshot, settings: [] });
    render(<EffectiveConfig client={client} />);
    const status = screen.getByRole('status');
    await waitFor(() =>
      expect(status).toHaveTextContent('No settings were reported in this snapshot.'),
    );
    expect(screen.getByRole('status')).toBe(status);
  });
});
