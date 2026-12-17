import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { PUBLIC_RECORD, PUBLIC_TRUST, publicClient } from '../test/public';
import { ReviewCard } from './ReviewCard';
import { connectionClient } from '../connections/client';

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-09-06T00:00:00Z'));
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it.each([false, true])(
  'continues once after three connections with prior landing consent: %s',
  async (landingConfirmed) => {
    const client = publicClient();
    const services = ['chrono-llm', 'ornn-api', 'api-github'];
    const record = {
      ...(landingConfirmed ? PUBLIC_TRUST : PUBLIC_RECORD),
      state: 'draft' as const,
      confirmations: landingConfirmed
        ? [
            {
              surface: 'landing' as const,
              trust_confirmed_digest: PUBLIC_TRUST.trust.confirmation_digest,
              acknowledgements: [],
              confirmed_at: PUBLIC_RECORD.created_at,
            },
          ]
        : [],
      review: {
        can_start_now: false,
        needs: services.map((service) => ({ type: 'connection' as const, service })),
      },
    };
    const connected = new Set<string>();
    vi.spyOn(connectionClient, 'check').mockImplementation(async () => ({
      owner: 'owner',
      ready: connected.size === services.length,
      checked_at: record.created_at,
      services: services.map((service) => ({
        service,
        display_name: service,
        kind: service === 'chrono-llm' ? 'codex' : 'nyxid',
        state: connected.has(service) ? 'satisfied' : 'missing',
        connection_mode: 'hosted',
      })),
    }));
    vi.spyOn(connectionClient, 'start').mockImplementation(async (_target, active) => ({
      ...active,
      owner: 'owner',
      hosted_url: 'https://identity.example.test/connect',
      expires_at: '2026-09-06T00:10:00Z',
    }));
    vi.spyOn(window, 'open').mockReturnValue(null);
    render(
      <ReviewCard
        expectedSubject="owner"
        client={client}
        record={record}
        onChanged={vi.fn()}
        onClose={vi.fn()}
      />,
    );
    await act(async () => undefined);
    expect(
      screen.getByRole('dialog', { name: 'NyxID Service Connection Verification' }),
    ).toBeInTheDocument();
    expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Review and continue' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Verify connections' })).toBeDisabled();
    expect(client.requests.start).not.toHaveBeenCalled();
    await act(async () => vi.dynamicImportSettled());
    fireEvent.click(screen.getByRole('button', { name: 'Connect all' }));
    await act(async () => undefined);
    for (const service of services) {
      connected.add(service);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2000);
      });
    }
    expect(client.requests.start).toHaveBeenCalledOnce();
    expect(client.requests.start).toHaveBeenCalledWith(
      record.id,
      { trust_confirmed_digest: undefined, acknowledgements: [] },
      expect.any(Object),
    );
    expect(client.requests.createOrResumeBound).not.toHaveBeenCalled();
  },
);
