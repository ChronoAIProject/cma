import { screen, waitFor, fireEvent, cleanup, act } from '@testing-library/react';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { AuthContextProvider } from '../auth/context';
import { createMockAuthProvider } from '../auth/mock';
import { ServicePage } from './ServicePage';
import { ServiceMenu } from './ServiceMenu';
import { teamChannel } from '../../build/fixtures/eventGateway';
import { ChannelEditor } from './ChannelEditor';
import { parseRoute, routePath } from '../routing/routes';
afterEach(() => {
  cleanup();
  window.history.replaceState({}, '', '/');
  vi.unstubAllGlobals();
});
describe('independent CMA service navigation', () => {
  it('preserves an in-flight and uncertain Channel save across a failed refresh', async () => {
    const session = {
      authenticated: true,
      subject: 'owner',
      permissions: ['cma-eg:admin'],
      expires_at: Math.floor(Date.now() / 1000) + 3600,
    };
    let failWrite!: (error: Error) => void;
    const pendingWrite = new Promise<Response>((_resolve, reject) => {
      failWrite = reject;
    });
    const writes: RequestInit[] = [];
    const saved = {
      ...teamChannel,
      version: teamChannel.version + 1,
      definition: { ...teamChannel.definition, name: 'Retained channel' },
    };
    let sessionChecks = 0;
    vi.stubGlobal(
      'fetch',
      vi.fn(async (url: string, init: RequestInit = {}) => {
        if (url.endsWith('/auth/session')) {
          if (++sessionChecks === 2) throw new TypeError('Session refresh interrupted');
          return new Response(JSON.stringify(session));
        }
        expect(url).toBe(`/api/event-gateway/v1/channels/${teamChannel.channel_id}`);
        expect(init.method).toBe('PUT');
        writes.push(init);
        return writes.length === 1 ? pendingWrite : Response.json(saved);
      }),
    );
    const done = vi.fn();
    render(
      <ServicePage service="event-gateway">
        {(_, denied) => <ChannelEditor channel={teamChannel} denied={denied} onDone={done} />}
      </ServicePage>,
    );
    const input = await screen.findByLabelText('Channel name');
    fireEvent.change(input, { target: { value: 'Retained channel' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save channel' }));
    await waitFor(() => expect(writes).toHaveLength(1));
    fireEvent.focus(window);
    await screen.findByText('Session refresh interrupted');
    expect(screen.getByLabelText('Channel name')).toBe(input);
    expect(input).toHaveValue('Retained channel');
    expect(screen.getByRole('button', { name: 'Submitting…' })).toBeDisabled();
    await act(async () => {
      failWrite(new TypeError('Write response interrupted'));
    });
    expect(await screen.findByRole('button', { name: 'Retry same request' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull());
    expect(screen.getByLabelText('Channel name')).toBe(input);
    fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
    await waitFor(() => expect(done).toHaveBeenCalledExactlyOnceWith(saved));
    expect(writes).toHaveLength(2);
    expect(new Headers(writes[0]?.headers).get('Idempotency-Key')).toBeTruthy();
    expect(writes[1]?.body).toBe(writes[0]?.body);
    expect(writes[1]?.headers).toEqual(writes[0]?.headers);
  });

  it.each([401, 403])(
    'keeps HTTP %i Channel save refusal after a late session check',
    async (status) => {
      const session = {
        authenticated: true,
        subject: 'owner',
        permissions: ['cma-eg:admin'],
        expires_at: Math.floor(Date.now() / 1000) + 3600,
      };
      let finishCheck!: (response: Response) => void;
      const pendingCheck = new Promise<Response>((resolve) => {
        finishCheck = resolve;
      });
      let checks = 0;
      const save = vi.fn(async () => Response.json({ detail: 'Write refused' }, { status }));
      const fetcher = vi.fn((url: string, init: RequestInit = {}) => {
        if (url.endsWith('/auth/session')) {
          return ++checks === 1 ? Promise.resolve(Response.json(session)) : pendingCheck;
        }
        expect(url).toBe(`/api/event-gateway/v1/channels/${teamChannel.channel_id}`);
        expect(init.method).toBe('PUT');
        return save();
      });
      vi.stubGlobal('fetch', fetcher);
      render(
        <ServicePage service="event-gateway">
          {(_, denied) => <ChannelEditor channel={teamChannel} denied={denied} onDone={vi.fn()} />}
        </ServicePage>,
      );
      const submit = await screen.findByRole('button', { name: 'Save channel' });
      fireEvent.focus(window);
      await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
      fireEvent.click(submit);
      const refusal =
        status === 401
          ? screen.findByRole('link', { name: 'Sign in with NyxID' })
          : screen.findByText("Your account doesn't have Event Gateway permissions.");
      expect(await refusal).toBeVisible();
      expect(save).toHaveBeenCalledOnce();
      await act(async () => {
        finishCheck(new Response(JSON.stringify(session)));
      });
      expect(await refusal).toBeVisible();
      expect(screen.queryByRole('button', { name: 'Save channel' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Retry same request' })).toBeNull();
    },
  );

  it('keeps Image Manager unavailable through direct navigation without opening its service', async () => {
    window.history.replaceState({}, '', '/image-manager');
    const fetcher = vi.fn();
    vi.stubGlobal('fetch', fetcher);
    render(
      <AuthContextProvider provider={createMockAuthProvider({ initiallyAuthenticated: true })}>
        <App />
      </AuthContextProvider>,
    );
    await screen.findByRole('button', { name: /account menu/i });
    fireEvent.click(screen.getByRole('button', { name: /^Service: / }));
    expect(screen.queryByRole('menuitemradio', { name: /^Image Manager/ })).not.toBeInTheDocument();
    expect(screen.queryByText('Create an image')).not.toBeInTheDocument();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it('uses enabled service URLs, and preserves modified clicks', () => {
    const navigate = vi.fn();
    render(<ServiceMenu route={{ kind: 'event_gateway' }} onNavigate={navigate} />);
    fireEvent.click(screen.getByRole('button', { name: 'Service: Event Gateway' }));
    expect(screen.getByRole('menuitemradio', { name: 'Event Gateway' })).toHaveAttribute(
      'aria-checked',
      'true',
    );
    expect(screen.getByRole('menuitemradio', { name: 'Event Gateway' })).toHaveAttribute(
      'href',
      '/event-gateway',
    );
    expect(screen.queryByRole('menuitemradio', { name: /^Image Manager/ })).not.toBeInTheDocument();
    const agent = screen.getByRole('menuitemradio', { name: 'Agent Manager' });
    expect(agent).toHaveAttribute('href', '/agent-manager');
    fireEvent.click(agent, { ctrlKey: true });
    expect(navigate).not.toHaveBeenCalled();
    fireEvent.click(agent);
    expect(navigate).toHaveBeenCalledWith({ kind: 'agent_manager' });
    for (const kind of ['agent_manager', 'event_gateway'] as const)
      expect(parseRoute(routePath({ kind }))).toEqual({ kind });
    expect(parseRoute('/image-manager')).toEqual({ kind: 'not_found', pathname: '/image-manager' });
  });

  it('names a consumer route as Event Gateway in the service menu', () => {
    render(<ServiceMenu route={{ kind: 'bots' }} onNavigate={vi.fn()} />);
    expect(screen.getByRole('button', { name: 'Service: Event Gateway' })).toBeInTheDocument();
  });

  it('a gateway authorization failure remains local to the gateway', async () => {
    const fetcher = vi.fn().mockResolvedValue(new Response('', { status: 401 }));
    vi.stubGlobal('fetch', fetcher);
    render(<ServicePage service="event-gateway">{() => <p>private channels</p>}</ServicePage>);
    expect(await screen.findByRole('link', { name: 'Sign in with NyxID' })).toHaveAttribute(
      'href',
      '/auth/login?return_to=%2Fevent-gateway',
    );
    expect(screen.queryByText('private channels')).toBeNull();
    expect(fetcher.mock.calls[0]?.[0]).toBe('/api/event-gateway/auth/session');
  });
});
