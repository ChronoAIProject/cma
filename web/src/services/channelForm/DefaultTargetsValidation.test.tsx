import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { fixtureProfile } from './model.fixtures';
import {
  consumerIdErrorMessage,
  duplicateTargetErrorMessage,
  emptyTargetsErrorMessage,
  maxTargetsOverflowMessage,
  pendingTargetErrorMessage,
  unknownTargetErrorMessage,
} from '../studio/contracts/routing';

const reviewerId = 'csm_0123456789ab';
const triageId = 'csm_0123456789cd';
const nyxPendingId = 'csm_abcdef012345';
const unknownId = 'csm_0000000000ff';

function consumerFixture(id: string, name: string, label: string, pending = false) {
  return {
    id,
    name,
    label,
    profile: fixtureProfile('owner'),
    profile_digest: 'digest',
    provider: { slug: 'cma', binding_id: `binding_${name}` },
    agent_key_hash: `public_hash_${name}`,
    pending,
    created_at: '2026-10-01T00:00:00Z',
  };
}

function channelFixture(routingOverrides: Record<string, unknown> = {}): Channel {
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
        default_consumer: { name: 'lead' },
        consumers: [
          consumerFixture(reviewerId, 'reviewer', 'Reviewer', false),
          consumerFixture(nyxPendingId, 'nyx', 'Nyx', true),
        ],
        rules: [],
        default_targets: ['default'],
        max_targets: 4,
        reply_label: 'auto',
        ...routingOverrides,
      },
    },
    endpoints: {
      custom_event_url: 'https://example.test/events',
      nyxid_callback_url: 'https://example.test/callback',
    },
  };
}

function mockSaveFetcher(channel: Channel) {
  return vi.fn<typeof fetch>().mockImplementation(async (_url, init) => {
    const { routing } = JSON.parse(String(init?.body));
    return Response.json({
      ...channel,
      version: channel.version + 1,
      definition: { ...channel.definition, routing },
    });
  });
}

afterEach(() => vi.unstubAllGlobals());

describe('Default consumer IDs validation', () => {
  it('selects ready attached consumers, prevents duplicates and pending picks, blocks empty sets, and saves valid targets', async () => {
    const channel = channelFixture({ max_targets: 3 });
    const fetcher = mockSaveFetcher(channel);
    vi.stubGlobal('fetch', fetcher);

    render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save routing' });
    const group = screen.getByRole('group', { name: 'Default consumer IDs' });

    // Free-text editing is replaced with consumer selectors.
    expect(within(group).queryByRole('textbox')).not.toBeInTheDocument();
    expect(save).toBeEnabled();

    // Emptying default targets blocks Save routing with an accessible error.
    await user.click(within(group).getByRole('button', { name: 'Remove Default consumer IDs 1' }));
    expect(within(group).getByText(emptyTargetsErrorMessage)).toBeVisible();
    const addButton = within(group).getByRole('button', { name: 'Add Default consumer IDs' });
    expect(addButton).toHaveAccessibleDescription(emptyTargetsErrorMessage);
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();

    // Re-adding restores default, and adding a second row picks the ready Reviewer (skipping pending Nyx).
    await user.click(addButton);
    expect(save).toBeEnabled();
    await user.click(addButton);
    const secondTarget = within(group).getByRole('button', { name: 'Default consumer IDs 2' });
    expect(secondTarget).toHaveTextContent(`Reviewer (${reviewerId})`);
    expect(addButton).toBeDisabled();
    expect(
      within(group).getByText('All ready channel consumers are already targeted.'),
    ).toBeVisible();

    // Already-targeted and pending consumers are unavailable in the picker menu.
    await user.click(secondTarget);
    const alreadyTargeted = screen.getByRole('option', {
      name: /lead \(default\).*Already targeted/,
    });
    const pendingOption = screen.getByRole('option', {
      name: new RegExp(`Nyx \\(${nyxPendingId}, pending\\).*Pending setup`),
    });
    expect(alreadyTargeted).toHaveAttribute('aria-disabled', 'true');
    expect(pendingOption).toHaveAttribute('aria-disabled', 'true');
    await user.click(alreadyTargeted);
    await user.click(pendingOption);
    expect(secondTarget).toHaveTextContent(`Reviewer (${reviewerId})`);
    await user.keyboard('{Escape}');

    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      routing: { default_targets: ['default', reviewerId] },
    });
    await screen.findByText('Changes saved.');
  });

  it.each([
    ['blank target', [''], 0, consumerIdErrorMessage, '(empty)', 'Invalid consumer ID'],
    [
      'whitespace-only target',
      ['   '],
      0,
      consumerIdErrorMessage,
      '(empty)',
      'Invalid consumer ID',
    ],
    [
      'malformed name target',
      ['reviewer'],
      0,
      consumerIdErrorMessage,
      'reviewer',
      'Invalid consumer ID',
    ],
    [
      'malformed spaced target',
      ['bad id'],
      0,
      consumerIdErrorMessage,
      'bad id',
      'Invalid consumer ID',
    ],
    [
      'unknown attached-syntax target',
      [unknownId],
      0,
      unknownTargetErrorMessage,
      unknownId,
      'Not attached',
    ],
    [
      'pending consumer target',
      [nyxPendingId],
      0,
      pendingTargetErrorMessage,
      `Nyx (${nyxPendingId}, pending)`,
      'Pending setup',
    ],
    [
      'duplicate targets',
      ['default', 'default'],
      1,
      duplicateTargetErrorMessage,
      'lead (default)',
      'Already targeted',
    ],
  ] as const)(
    'rejects loaded %s with row-level aria attributes and recovers when repaired',
    async (_label, targets, invalidIndex, expectedMessage, visibleLabel, unavailableReason) => {
      const channel = channelFixture({ default_targets: [...targets] });
      const fetcher = mockSaveFetcher(channel);
      vi.stubGlobal('fetch', fetcher);

      render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
      const user = userEvent.setup();
      const save = screen.getByRole('button', { name: 'Save routing' });
      const offending = screen.getByRole('button', {
        name: `Default consumer IDs ${invalidIndex + 1}`,
      });

      expect(offending).toHaveTextContent(visibleLabel);
      expect(offending).toHaveAttribute('aria-invalid', 'true');
      expect(offending).toHaveAccessibleDescription(expectedMessage);
      expect(screen.getByText(expectedMessage)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();

      await user.click(offending);
      const disabledOption = screen.getByRole('option', {
        name: new RegExp(unavailableReason),
      });
      expect(disabledOption).toHaveAttribute('aria-disabled', 'true');

      if (targets.length === 2) {
        await user.keyboard('{Escape}');
        await user.click(screen.getByRole('button', { name: 'Remove Default consumer IDs 2' }));
      } else {
        await user.click(screen.getByRole('option', { name: `Reviewer (${reviewerId})` }));
      }
      expect(screen.queryByText(expectedMessage)).not.toBeInTheDocument();
      expect(save).toBeEnabled();
    },
  );

  it('enforces max_targets and global maximum of 8 even when max_targets is out of range', async () => {
    const channel = channelFixture({
      consumers: [
        consumerFixture(reviewerId, 'reviewer', 'Reviewer', false),
        consumerFixture(triageId, 'triage', 'Triage', false),
      ],
      default_targets: ['default', reviewerId, triageId],
      max_targets: 2,
    });
    const fetcher = mockSaveFetcher(channel);
    vi.stubGlobal('fetch', fetcher);

    const { unmount } = render(
      <ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />,
    );
    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save routing' });
    const thirdTarget = screen.getByRole('button', { name: 'Default consumer IDs 3' });

    expect(screen.getByText(maxTargetsOverflowMessage(2))).toBeVisible();
    expect(thirdTarget).toHaveAttribute('aria-invalid', 'true');
    expect(thirdTarget).toHaveAccessibleDescription(maxTargetsOverflowMessage(2));
    expect(screen.getByRole('button', { name: 'Add Default consumer IDs' })).toBeDisabled();
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();

    // Raising max_targets to 3 clears the overflow error and enables Save routing.
    const maxInput = screen.getByRole('spinbutton', { name: 'Maximum consumers per event' });
    fireEvent.change(maxInput, { target: { value: '3' } });
    expect(thirdTarget).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();
    unmount();

    // 9 default targets remain rejected against the global maximum of 8 even when max_targets is 9.
    const sevenReady = Array.from({ length: 7 }, (_, i) =>
      consumerFixture(`csm_00000000000${i}`, `ready${i}`, `Ready ${i}`, false),
    );
    const overGlobal = channelFixture({
      consumers: sevenReady,
      default_targets: ['default', ...sevenReady.map((c) => c.id), 'default'],
      max_targets: 9,
    });
    render(<ChannelStudio channel={overGlobal} onDone={vi.fn()} denied={vi.fn()} />);
    const ninth = screen.getByRole('button', { name: 'Default consumer IDs 9' });
    expect(screen.getByText(maxTargetsOverflowMessage(8))).toBeVisible();
    expect(ninth).toHaveAttribute('aria-invalid', 'true');
    expect(ninth).toHaveAccessibleDescription(
      `${duplicateTargetErrorMessage} ${maxTargetsOverflowMessage(8)}`,
    );
    expect(screen.getByRole('button', { name: 'Save routing' })).toBeDisabled();

    // Removing the 9th entry and fixing max_targets to 8 recovers cleanly.
    await user.click(screen.getByRole('button', { name: 'Remove Default consumer IDs 9' }));
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Maximum consumers per event' }), {
      target: { value: '8' },
    });
    expect(screen.queryByText(maxTargetsOverflowMessage(8))).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save routing' })).toBeEnabled();
  });

  it.each([
    {
      pointer: '/routing/default_targets',
      detail: 'must name 1 to max_targets ready consumers',
      label: 'Default consumer IDs',
      rowName: 'Default consumer IDs 1',
    },
    {
      pointer: '/routing/default_targets/1',
      detail: 'consumer is pending setup',
      label: 'Default consumer IDs 2',
      rowName: 'Default consumer IDs 2',
    },
  ])(
    'maps server validation error at $pointer and preserves the current valid list',
    async ({ pointer, detail, label, rowName }) => {
      const channel = channelFixture({
        default_targets: ['default', reviewerId],
        max_targets: 2,
      });
      const fetcher = vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(
          new Response(
            JSON.stringify({
              status: 400,
              code: 'invalid_request',
              detail: `${pointer}: ${detail}`,
            }),
            { status: 400, headers: { 'Content-Type': 'application/problem+json' } },
          ),
        )
        .mockImplementationOnce(async (_url, init) => {
          const { routing } = JSON.parse(String(init?.body));
          return Response.json({
            ...channel,
            version: 8,
            definition: { ...channel.definition, routing },
          });
        });
      vi.stubGlobal('fetch', fetcher);

      render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
      const user = userEvent.setup();
      await user.click(screen.getByRole('button', { name: 'Save routing' }));

      const alert = await screen.findByRole('alert');
      expect(alert).toHaveTextContent(`${label}: ${detail}`);
      const affected = screen.getByRole('button', { name: rowName });
      expect(affected).toHaveAttribute('aria-invalid', 'true');
      expect(affected).toHaveFocus();
      expect(screen.getByText(detail)).toBeVisible();

      // Current valid default targets remain intact after the rejected save.
      expect(screen.getByRole('button', { name: 'Default consumer IDs 1' })).toHaveTextContent(
        'lead (default)',
      );
      expect(screen.getByRole('button', { name: 'Default consumer IDs 2' })).toHaveTextContent(
        `Reviewer (${reviewerId})`,
      );
      expect(screen.queryByText('Changes saved.')).not.toBeInTheDocument();

      // Subsequent valid edit clears the server alert and saves cleanly.
      await user.click(screen.getByRole('button', { name: 'Remove Default consumer IDs 2' }));
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      await user.click(screen.getByRole('button', { name: 'Save routing' }));
      await screen.findByText('Changes saved.');
      expect(fetcher).toHaveBeenCalledTimes(2);
    },
  );

  it('keeps consumer policy saves unblocked by an unsaved invalid default_targets draft', async () => {
    const channel = channelFixture();
    const view = (section: EditorSection) => (
      <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
    );
    const { rerender } = render(view({ kind: 'channel' }));
    await userEvent.click(screen.getByRole('button', { name: 'Remove Default consumer IDs 1' }));
    expect(screen.getByRole('button', { name: 'Save routing' })).toBeDisabled();

    rerender(view({ kind: 'consumer', id: 'default' }));
    expect(screen.getByRole('button', { name: 'Save consumer policy' })).toBeEnabled();
  });
});
