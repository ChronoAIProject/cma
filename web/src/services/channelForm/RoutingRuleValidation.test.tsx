import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { fixtureProfile } from './model.fixtures';
import {
  activityKindErrorMessage,
  consumerIdErrorMessage,
  duplicateRuleIdErrorMessage,
  duplicateTargetErrorMessage,
  emptyTargetsErrorMessage,
  maxTargetsOverflowMessage,
  ruleIdErrorMessage,
  ruleIdPattern,
  unknownTargetErrorMessage,
} from '../studio/contracts/routing';

const reviewerId = 'csm_0123456789ab';
const nyxId = 'csm_abcdef012345';
const unknownId = 'csm_0000000000ff';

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
          {
            id: reviewerId,
            name: 'reviewer',
            label: 'Reviewer',
            profile: fixtureProfile('owner'),
            profile_digest: 'digest',
            provider: { slug: 'cma', binding_id: 'binding_reviewer' },
            agent_key_hash: 'public_hash',
            pending: false,
            created_at: '2026-10-01T00:00:00Z',
          },
          {
            id: nyxId,
            name: 'nyx',
            label: 'Nyx',
            profile: fixtureProfile('owner'),
            profile_digest: 'digest',
            provider: { slug: 'cma', binding_id: 'binding_nyx' },
            agent_key_hash: 'public_hash_2',
            pending: true,
            created_at: '2026-10-01T00:00:00Z',
          },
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
      version: 8,
      definition: { ...channel.definition, routing },
    });
  });
}

afterEach(() => vi.unstubAllGlobals());

describe('Routing rule editor validation', () => {
  it('keeps keyboard focus with the same routing rule across consecutive moves', async () => {
    const channel = channelFixture({
      rules: ['a', 'b', 'c'].map((id) => ({ id, when: {}, targets: ['default'] })),
    });
    render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
    const user = userEvent.setup();
    const order = () =>
      screen
        .getAllByRole<HTMLInputElement>('textbox', { name: /^Rule \d+ ID$/ })
        .map((input) => input.value);

    screen.getByRole('button', { name: 'Move rule 3 up' }).focus();
    await user.keyboard('{Enter}');
    expect(order()).toEqual(['a', 'c', 'b']);
    expect(screen.getByRole('button', { name: 'Move rule 2 up' })).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(order()).toEqual(['c', 'a', 'b']);
    expect(screen.getByRole('button', { name: 'Move rule 1 up' })).toBeDisabled();
    expect(screen.getByRole('textbox', { name: 'Rule 1 ID' })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Add Rule 1 Source IDs' })).toHaveFocus();
  });

  it('generates a valid <=32-char Rule ID, enforces RuleId grammar and uniqueness, and blocks invalid saves', async () => {
    const channel = channelFixture();
    const fetcher = mockSaveFetcher(channel);
    vi.stubGlobal('fetch', fetcher);

    render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save routing' });

    await user.click(screen.getByRole('button', { name: 'Add routing rule' }));
    const rule1Id = screen.getByRole('textbox', { name: 'Rule 1 ID' }) as HTMLInputElement;
    expect(rule1Id.value.length).toBeLessThanOrEqual(32);
    expect(rule1Id).toHaveAttribute('required');
    expect(rule1Id).toHaveAttribute('minlength', '1');
    expect(rule1Id).toHaveAttribute('maxlength', '32');
    expect(rule1Id).toHaveAttribute('pattern', ruleIdPattern);
    expect(rule1Id).toBeValid();
    expect(rule1Id).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();

    for (const invalid of ['', '   ', 'Rule', 'rule.1', 'rule 1', 'r'.repeat(33)]) {
      fireEvent.change(rule1Id, { target: { value: invalid } });
      expect(rule1Id).toBeInvalid();
      expect(rule1Id.validity.valid).toBe(false);
      expect(rule1Id).toHaveAttribute('aria-invalid', 'true');
      expect(rule1Id).toHaveAccessibleDescription(`Required. ${ruleIdErrorMessage}`);
      expect(screen.getByText(ruleIdErrorMessage)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();
    }

    fireEvent.change(rule1Id, { target: { value: 'lark-ops_1' } });
    expect(rule1Id).toBeValid();
    expect(rule1Id).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();

    // Duplicate rule ID across rules is rejected with field-associated errors.
    await user.click(screen.getByRole('button', { name: 'Add routing rule' }));
    const rule2Id = screen.getByRole('textbox', { name: 'Rule 2 ID' }) as HTMLInputElement;
    fireEvent.change(rule2Id, { target: { value: 'lark-ops_1' } });
    expect(rule1Id).toHaveAttribute('aria-invalid', 'true');
    expect(rule2Id).toHaveAttribute('aria-invalid', 'true');
    expect(rule2Id).toBeInvalid();
    expect(rule2Id).toHaveAccessibleDescription(`Required. ${duplicateRuleIdErrorMessage}`);
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();

    fireEvent.change(rule2Id, { target: { value: 'fallback_2' } });
    expect(rule1Id).toBeValid();
    expect(rule2Id).toBeValid();
    expect(save).toBeEnabled();

    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      routing: {
        rules: [
          { id: 'lark-ops_1', targets: ['default'] },
          { id: 'fallback_2', targets: ['default'] },
        ],
      },
    });
    await screen.findByText('Changes saved.');
  });

  it('uses closed-vocabulary checkboxes for Activity kinds and flags unexpected loaded values', async () => {
    const channel = channelFixture({
      rules: [{ id: 'ops', when: { kinds: ['not-a-kind'] }, targets: ['default'] }],
    });
    const fetcher = mockSaveFetcher(channel);
    vi.stubGlobal('fetch', fetcher);

    render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save routing' });
    const kindsGroup = screen.getByRole('group', { name: 'Rule 1 Activity kinds' });

    // No arbitrary text inputs exist inside Activity kinds.
    expect(within(kindsGroup).queryByRole('textbox')).not.toBeInTheDocument();
    expect(within(kindsGroup).getByText(activityKindErrorMessage)).toBeVisible();
    expect(within(kindsGroup).getByText('Unsupported activity kind: not-a-kind')).toBeVisible();
    const messageBox = within(kindsGroup).getByRole('checkbox', { name: 'Message' });
    const eventBox = within(kindsGroup).getByRole('checkbox', { name: 'Event' });
    expect(messageBox).toHaveAttribute('aria-invalid', 'true');
    expect(messageBox).toHaveAccessibleDescription(activityKindErrorMessage);
    expect(save).toBeDisabled();

    // Removing the unexpected server-loaded kind clears the error; selecting closed kinds saves cleanly.
    await user.click(
      within(kindsGroup).getByRole('button', { name: 'Remove Rule 1 unsupported activity kind 1' }),
    );
    expect(within(kindsGroup).queryByText(activityKindErrorMessage)).not.toBeInTheDocument();
    expect(messageBox).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();

    await user.click(messageBox);
    await user.click(eventBox);
    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      routing: {
        rules: [{ id: 'ops', when: { kinds: ['message', 'event'] }, targets: ['default'] }],
      },
    });
  });

  it('selects known consumers for targets, prevents duplicates, and blocks empty or max_targets-overflow sets', async () => {
    const channel = channelFixture({ max_targets: 2 });
    const fetcher = mockSaveFetcher(channel);
    vi.stubGlobal('fetch', fetcher);

    render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save routing' });

    await user.click(screen.getByRole('button', { name: 'Add routing rule' }));
    const targetsGroup = screen.getByRole('group', { name: 'Rule 1 target IDs' });
    expect(within(targetsGroup).queryByRole('textbox')).not.toBeInTheDocument();

    // Emptying targets blocks Save routing with an accessible field error.
    await user.click(
      within(targetsGroup).getByRole('button', { name: 'Remove Rule 1 target IDs 1' }),
    );
    expect(within(targetsGroup).getByText(emptyTargetsErrorMessage)).toBeVisible();
    const addTarget = within(targetsGroup).getByRole('button', { name: 'Add Rule 1 target IDs' });
    expect(addTarget).toHaveAccessibleDescription(emptyTargetsErrorMessage);
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();

    // Re-adding restores default, and adding a second target selects the next unused consumer.
    await user.click(addTarget);
    expect(save).toBeEnabled();
    await user.click(addTarget);
    expect(addTarget).toBeDisabled();

    // Already-targeted consumer is marked unavailable in the picker menu and cannot be picked.
    const secondTarget = within(targetsGroup).getByRole('button', { name: 'Rule 1 target IDs 2' });
    await user.click(secondTarget);
    const alreadyTargeted = screen.getByRole('option', {
      name: /lead \(default\).*Already targeted/,
    });
    expect(alreadyTargeted).toHaveAttribute('aria-disabled', 'true');
    await user.click(alreadyTargeted);
    expect(secondTarget).toHaveTextContent(`Reviewer (${reviewerId})`);
    await user.click(screen.getByRole('option', { name: `Nyx (${nyxId}, pending)` }));
    expect(save).toBeEnabled();

    // Lowering max_targets below the rule's target count flags overflow and disables Save routing.
    const maxTargetsInput = screen.getByRole('spinbutton', { name: 'Maximum consumers per event' });
    fireEvent.change(maxTargetsInput, { target: { value: '1' } });
    const overflowMsg = maxTargetsOverflowMessage(1);
    expect(within(targetsGroup).getByText(overflowMsg)).toBeVisible();
    expect(secondTarget).toHaveAttribute('aria-invalid', 'true');
    expect(secondTarget).toHaveAccessibleDescription(overflowMsg);
    expect(save).toBeDisabled();
    fireEvent.submit(save.closest('form')!);
    expect(fetcher).not.toHaveBeenCalled();

    // Restoring max_targets to 2 re-enables save and submits the ordered targets.
    fireEvent.change(maxTargetsInput, { target: { value: '2' } });
    expect(save).toBeEnabled();
    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      routing: { rules: [{ targets: ['default', nyxId] }] },
    });
  });

  it.each([
    ['invalid-syntax target', ['missing_consumer'], 0, consumerIdErrorMessage],
    ['unknown valid-syntax target', [unknownId], 0, unknownTargetErrorMessage],
    ['duplicate targets', ['default', 'default'], 1, duplicateTargetErrorMessage],
  ] as const)(
    'rejects loaded draft with %s and recovers cleanly when repaired',
    async (_label, targets, invalidIndex, expectedMessage) => {
      const channel = channelFixture({
        rules: [{ id: 'ops', when: {}, targets: [...targets] }],
      });
      const fetcher = mockSaveFetcher(channel);
      vi.stubGlobal('fetch', fetcher);

      render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
      const user = userEvent.setup();
      const save = screen.getByRole('button', { name: 'Save routing' });
      const offending = screen.getByRole('button', {
        name: `Rule 1 target IDs ${invalidIndex + 1}`,
      });

      expect(offending).toHaveAttribute('aria-invalid', 'true');
      expect(offending).toHaveAccessibleDescription(expectedMessage);
      expect(screen.getByText(expectedMessage)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();

      if (targets.length === 2) {
        await user.click(screen.getByRole('button', { name: 'Remove Rule 1 target IDs 2' }));
      } else {
        await user.click(offending);
        await user.click(screen.getByRole('option', { name: `Reviewer (${reviewerId})` }));
      }
      expect(screen.queryByText(expectedMessage)).not.toBeInTheDocument();
      expect(save).toBeEnabled();
    },
  );

  it.each([
    {
      pointer: '/routing/rules/1/id',
      detail: 'must be a unique rule id',
      label: 'Rule 2 ID',
      query: () => screen.getByRole('textbox', { name: 'Rule 2 ID' }),
    },
    {
      pointer: '/routing/rules/0/targets',
      detail: 'must name 1 to max_targets known consumers',
      label: 'Rule 1 target IDs',
      query: () => screen.getByRole('button', { name: 'Rule 1 target IDs 1' }),
    },
    {
      pointer: '/routing/rules/0/targets/0',
      detail: 'consumer is no longer attached',
      label: 'Rule 1 target IDs 1',
      query: () => screen.getByRole('button', { name: 'Rule 1 target IDs 1' }),
    },
    {
      pointer: '/routing/rules/0/when/kinds',
      detail: 'must contain at most 64 entries',
      label: 'Rule 1 Activity kinds',
      query: () =>
        within(screen.getByRole('group', { name: 'Rule 1 Activity kinds' })).getByRole('checkbox', {
          name: 'Message',
        }),
    },
  ])(
    'maps authoritative backend error at $pointer to its affected field',
    async ({ pointer, detail, label, query }) => {
      const channel = channelFixture({
        rules: [
          { id: 'rule_one', when: {}, targets: ['default'] },
          { id: 'rule_two', when: {}, targets: [reviewerId] },
        ],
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
      const affected = query();
      expect(affected).toHaveAttribute('aria-invalid', 'true');
      expect(affected).toHaveFocus();
      expect(screen.getByText(detail)).toBeVisible();

      fireEvent.change(screen.getByRole('textbox', { name: 'Rule 2 ID' }), {
        target: { value: 'rule_two_updated' },
      });
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(affected).not.toHaveAttribute('aria-invalid');

      await user.click(screen.getByRole('button', { name: 'Save routing' }));
      await screen.findByText('Changes saved.');
      expect(fetcher).toHaveBeenCalledTimes(2);
    },
  );

  it('keeps consumer policy saves unblocked by an unsaved invalid routing rule draft', async () => {
    const channel = channelFixture();
    const view = (section: EditorSection) => (
      <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
    );
    const { rerender } = render(view({ kind: 'channel' }));
    await userEvent.click(screen.getByRole('button', { name: 'Add routing rule' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Rule 1 ID' }), {
      target: { value: '   ' },
    });
    expect(screen.getByRole('button', { name: 'Save routing' })).toBeDisabled();

    rerender(view({ kind: 'consumer', id: 'default' }));
    expect(screen.getByRole('button', { name: 'Save consumer policy' })).toBeEnabled();
  });
});

it.each([
  ['event_types', 'Event types', 'qa.*.created'],
  ['event_sources', 'Event origins', 'urnqa*orders'],
])('identifies the invalid wildcard in Rule 2 %s', async (key, label, invalid) => {
  const channel = channelFixture({
    rules: [
      { id: 'first', when: {}, targets: ['default'] },
      { id: 'second', when: { [key]: [invalid] }, targets: ['default'] },
    ],
  });
  const fetcher = mockSaveFetcher(channel);
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio channel={channel} onDone={vi.fn()} denied={vi.fn()} />);
  const field = screen.getByRole('textbox', { name: `Rule 2 ${label} 1` });
  const save = screen.getByRole('button', { name: 'Save routing' });
  expect(field).toHaveAccessibleDescription(/single trailing asterisk/);
  await userEvent.click(save);
  expect(field).toHaveFocus();
  expect(fetcher).not.toHaveBeenCalled();

  fireEvent.change(field, { target: { value: 'qa.order.*' } });
  expect(field).toBeValid();
  await userEvent.click(save);
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
  expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body)).routing.rules[1].when[key]).toEqual([
    'qa.order.*',
  ]);
});

it('locates a refused reply display name and saves the corrected value', async () => {
  const channel = channelFixture();
  const fetcher = mockSaveFetcher(channel).mockResolvedValueOnce(
    Response.json(
      { detail: '/routing/default_consumer/label: must be 1 to 64 printable characters' },
      { status: 400 },
    ),
  );
  vi.stubGlobal('fetch', fetcher);
  render(
    <ChannelStudio
      channel={channel}
      section={{ kind: 'consumer', id: 'default' }}
      onDone={vi.fn()}
      denied={vi.fn()}
    />,
  );
  const field = screen.getByRole('textbox', { name: 'Reply display name' });
  const save = screen.getByRole('button', { name: 'Save consumer policy' });
  const maximum = 'a'.repeat(64);
  fireEvent.change(field, { target: { value: 'initial label' } });
  await userEvent.click(save);
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Reply display name: must be 1 to 64 printable characters',
  );
  await userEvent.click(screen.getByRole('button', { name: 'Review channel fields' }));
  expect(field).toHaveFocus();
  expect(field).toHaveAccessibleDescription(/1 to 64 printable characters/);
  expect(field).toBeInvalid();

  fireEvent.change(field, { target: { value: maximum } });
  expect(field).toBeValid();
  const correctedSave = screen.getByRole('button', { name: 'Save consumer policy' });
  expect(correctedSave).toBeEnabled();
  await userEvent.click(correctedSave);
  await waitFor(() => {
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(fetcher).toHaveBeenCalledTimes(2);
  });
});
