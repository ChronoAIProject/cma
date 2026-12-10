import { enterChannelField, enterStudioAgent, nextStudioStep } from './fields.test-support';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ChannelStudio } from '../studio/ChannelStudio';
import type { Channel } from '../channelTypes';
import type { EditorSection } from '../channelForm/model';
import { fixtureProfile } from './model.fixtures';
import {
  maxModelIdentifierBytes,
  maxProfileNameBytes,
  maxServiceScopeBytes,
  maxSkillIdBytes,
  modelNameError,
  modelServiceError,
  profileNameError,
  profileNameLengthMessage,
  profileNameRequiredMessage,
  profileNameWhitespaceMessage,
  serviceScopeError,
  serviceScopeLengthMessage,
  serviceScopeRequiredMessage,
  serviceScopeWhitespaceMessage,
  skillIdError,
  skillIdGrammarMessage,
  skillIdLengthMessage,
  skillIdPattern,
  skillIdRequiredMessage,
  skillIdWhitespaceMessage,
  skillVersionError,
} from '../studio/contracts/profile';

const blankValues = ['', ' ', '   ', '\t\r\n', '\u0085', '\u00A0', '\u00A0\u3000', '\u2003\u202F'];
const paddedValues = [
  ' value',
  'value ',
  ' value ',
  '\tvalue',
  'value\n',
  '\u00A0value',
  'value\u3000',
];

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

describe('profile identifier validators', () => {
  it('validates Agent configuration name blank, surrounding whitespace, and UTF-8 byte limits', () => {
    for (const valid of [
      'a',
      'Channel agent',
      'NyxBot 蛋糕店订单确认助手',
      'x'.repeat(maxProfileNameBytes),
      'é'.repeat(maxProfileNameBytes / 2),
    ]) {
      expect(profileNameError(valid)).toBeUndefined();
    }
    for (const blank of [...blankValues, undefined, null])
      expect(profileNameError(blank)).toBe(profileNameRequiredMessage);
    for (const padded of paddedValues)
      expect(profileNameError(padded)).toBe(profileNameWhitespaceMessage);
    for (const overlong of [
      'x'.repeat(maxProfileNameBytes + 1),
      'é'.repeat(maxProfileNameBytes / 2 + 1),
    ]) {
      expect(profileNameError(overlong)).toBe(profileNameLengthMessage);
    }
  });

  it('validates Service scope entries across blank, surrounding whitespace, and 512-byte bounds', () => {
    for (const valid of [
      'a',
      'chrono-llm-public',
      'aa480b39-3ba0-42af-9c21-10d02885337c',
      'x'.repeat(maxServiceScopeBytes),
      'é'.repeat(maxServiceScopeBytes / 2),
    ]) {
      expect(serviceScopeError(valid)).toBeUndefined();
    }
    for (const blank of [...blankValues, undefined, null])
      expect(serviceScopeError(blank)).toBe(serviceScopeRequiredMessage);
    for (const padded of paddedValues)
      expect(serviceScopeError(padded)).toBe(serviceScopeWhitespaceMessage);
    for (const overlong of [
      'x'.repeat(maxServiceScopeBytes + 1),
      'é'.repeat(maxServiceScopeBytes / 2 + 1),
    ]) {
      expect(serviceScopeError(overlong)).toBe(serviceScopeLengthMessage);
    }
  });

  it('enforces the exact runtime-safe Skill ID grammar (^[A-Za-z0-9_-]{1,64}$)', () => {
    for (const valid of [
      'a',
      '0',
      'nyxid',
      'ornn-agent-manual-cli',
      'skl_alpha',
      'Skill_1-A',
      'x'.repeat(maxSkillIdBytes),
    ]) {
      expect(skillIdError(valid)).toBeUndefined();
    }
    for (const blank of [...blankValues, undefined, null])
      expect(skillIdError(blank)).toBe(skillIdRequiredMessage);
    for (const padded of [' skill', 'skill ', '\u00A0skill', 'skill\u3000'])
      expect(skillIdError(padded)).toBe(skillIdWhitespaceMessage);
    expect(skillIdError('x'.repeat(maxSkillIdBytes + 1))).toBe(skillIdLengthMessage);
    for (const unsafe of [
      '../evil',
      '.hidden',
      'has.dot',
      'my skill',
      'skill/1',
      'skill\\1',
      'skill@1',
      'skl\t1',
      'é',
    ]) {
      expect(skillIdError(unsafe)).toBe(skillIdGrammarMessage);
    }
  });

  it('validates optional skill versions and required model identifiers consistently', () => {
    expect(skillVersionError(undefined)).toBeUndefined();
    expect(skillVersionError('1.2')).toBeUndefined();
    expect(skillVersionError('@latest')).toBeUndefined();
    expect(skillVersionError('   ')).toBeTruthy();
    expect(skillVersionError(' 1.2')).toBeTruthy();
    expect(skillVersionError('x'.repeat(129))).toBeTruthy();

    expect(modelServiceError('chrono-llm-public')).toBeUndefined();
    expect(modelServiceError('   ')).toBeTruthy();
    expect(modelServiceError(' openai ')).toBeTruthy();
    expect(modelServiceError('x'.repeat(maxModelIdentifierBytes + 1))).toBeTruthy();

    expect(modelNameError(undefined, true)).toBeUndefined();
    expect(modelNameError('', true)).toBeUndefined();
    expect(modelNameError('', false)).toBeTruthy();
    expect(modelNameError('   ', true)).toBeTruthy();
    expect(modelNameError(' gpt-6', true)).toBeTruthy();
    expect(modelNameError('gpt-6', false)).toBeUndefined();
  });
});

describe('Profile identifier validation in ChannelStudio', () => {
  it('blocks whitespace-only, padded, and overlong Agent configuration names and saves valid names', async () => {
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

    const user = userEvent.setup();
    const nameInput = screen.getByLabelText('Agent configuration name') as HTMLInputElement;
    const save = screen.getByRole('button', { name: 'Save agent settings' });
    expect(nameInput).toHaveAttribute('required');
    expect(nameInput).toHaveAttribute('maxlength', String(maxProfileNameBytes));
    expect(save).toBeEnabled();

    for (const [invalid, expected] of [
      ['', profileNameRequiredMessage],
      ['   ', profileNameRequiredMessage],
      ['\u00A0\u3000', profileNameRequiredMessage],
      [' name', profileNameWhitespaceMessage],
      ['name ', profileNameWhitespaceMessage],
      ['é'.repeat(maxProfileNameBytes / 2 + 1), profileNameLengthMessage],
    ] as const) {
      fireEvent.change(nameInput, { target: { value: invalid } });
      expect(nameInput).toHaveAttribute('aria-invalid', 'true');
      expect(nameInput).toBeInvalid();
      expect(nameInput.validity.valid).toBe(false);
      expect(nameInput).toHaveAccessibleDescription(`Required. ${expected}`);
      expect(screen.getByText(expected)).toBeVisible();
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();
      expect(nameInput).toHaveFocus();
      expect(screen.getByRole('alert')).toHaveTextContent(`Agent configuration name: ${expected}`);
      expect(screen.getByRole('alert')).not.toHaveTextContent('/profile/');
    }

    fireEvent.change(nameInput, { target: { value: 'NyxBot 蛋糕店订单确认助手' } });
    expect(nameInput).not.toHaveAttribute('aria-invalid');
    expect(nameInput).toBeValid();
    expect(save).toBeEnabled();

    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      profile: { metadata: { name: 'NyxBot 蛋糕店订单确认助手' } },
    });
    await screen.findByText('Changes saved.');
  });

  it('validates Service scope rows individually and targets the exact invalid entry', async () => {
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
    await user.click(screen.getByRole('button', { name: 'Add Service scope' }));

    const row1 = screen.getByLabelText('Service scope 1') as HTMLInputElement;
    const row3 = screen.getByLabelText('Service scope 3') as HTMLInputElement;
    expect(row1).toBeValid();
    expect(row1).not.toHaveAttribute('aria-invalid');
    expect(row3).toHaveAttribute('required');
    expect(row3).toHaveAttribute('aria-invalid', 'true');
    expect(row3).toBeInvalid();
    expect(save).toBeDisabled();

    for (const [invalid, expected] of [
      ['   ', serviceScopeRequiredMessage],
      ['\u00A0\u3000', serviceScopeRequiredMessage],
      ['service ', serviceScopeWhitespaceMessage],
      [' service', serviceScopeWhitespaceMessage],
      ['x'.repeat(maxServiceScopeBytes + 1), serviceScopeLengthMessage],
    ] as const) {
      fireEvent.change(row3, { target: { value: invalid } });
      expect(row3).toHaveAttribute('aria-invalid', 'true');
      expect(row3).toBeInvalid();
      expect(row3).toHaveAccessibleDescription(`Required. ${expected}`);
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();
      expect(row3).toHaveFocus();
      expect(screen.getByRole('alert')).toHaveTextContent(`Service scope 3: ${expected}`);
    }

    fireEvent.change(row3, { target: { value: 'github' } });
    expect(row3).toBeValid();
    expect(row3).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();
  });

  it('rejects blank, padded, and runtime-unsafe Skill IDs and saves valid skills', async () => {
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

    const user = userEvent.setup();
    const save = screen.getByRole('button', { name: 'Save agent settings' });
    await user.click(screen.getByRole('button', { name: 'Add skill' }));
    await user.click(screen.getByRole('button', { name: 'Add skill' }));

    const skill1 = screen.getByLabelText('Skill 1 ID') as HTMLInputElement;
    const skill2 = screen.getByLabelText('Skill 2 ID') as HTMLInputElement;
    expect(skill2).toHaveAttribute('required');
    expect(skill2).toHaveAttribute('minlength', '1');
    expect(skill2).toHaveAttribute('maxlength', String(maxSkillIdBytes));
    expect(skill2).toHaveAttribute('pattern', skillIdPattern);

    fireEvent.change(skill1, { target: { value: 'nyxid' } });
    expect(skill1).toBeValid();
    expect(skill1).not.toHaveAttribute('aria-invalid');

    for (const [invalid, expected] of [
      ['', skillIdRequiredMessage],
      ['   ', skillIdRequiredMessage],
      ['\u00A0\u3000', skillIdRequiredMessage],
      [' skill', skillIdWhitespaceMessage],
      ['skill ', skillIdWhitespaceMessage],
      ['../evil', skillIdGrammarMessage],
      ['my skill', skillIdGrammarMessage],
      ['skill/1', skillIdGrammarMessage],
      ['skill@1', skillIdGrammarMessage],
      ['x'.repeat(maxSkillIdBytes + 1), skillIdLengthMessage],
    ] as const) {
      fireEvent.change(skill2, { target: { value: invalid } });
      expect(skill2).toHaveAttribute('aria-invalid', 'true');
      expect(skill2).toBeInvalid();
      expect(skill2).toHaveAccessibleDescription(`Required. ${expected}`);
      expect(save).toBeDisabled();
      fireEvent.submit(save.closest('form')!);
      expect(fetcher).not.toHaveBeenCalled();
      expect(skill2).toHaveFocus();
      expect(screen.getByRole('alert')).toHaveTextContent(`Skill 2 ID: ${expected}`);
    }

    fireEvent.change(skill2, { target: { value: 'ornn-agent-manual-cli' } });
    expect(skill2).toBeValid();
    expect(skill2).not.toHaveAttribute('aria-invalid');
    expect(save).toBeEnabled();

    await user.click(save);
    await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
    expect(JSON.parse(String(fetcher.mock.calls[0]![1]?.body))).toMatchObject({
      expected_version: 7,
      profile: {
        context: {
          skills: [
            { source: 'ornn', id: 'nyxid' },
            { source: 'ornn', id: 'ornn-agent-manual-cli' },
          ],
        },
      },
    });
  });

  it('keeps free-form Description and System prompt permitting whitespace without disabling Save', () => {
    render(
      <ChannelStudio
        channel={channelFixture()}
        section={{ kind: 'consumer', id: 'default' }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />,
    );

    const description = screen.getByLabelText('Description');
    const prompt = screen.getByLabelText('System prompt');
    const save = screen.getByRole('button', { name: 'Save agent settings' });

    for (const candidate of ['', '   ', '\u00A0\u3000', ' leading and trailing ']) {
      fireEvent.change(description, { target: { value: candidate } });
      fireEvent.change(prompt, { target: { value: candidate } });
      expect(description).not.toHaveAttribute('aria-invalid');
      expect(prompt).not.toHaveAttribute('aria-invalid');
      expect(save).toBeEnabled();
    }
  });

  it('blocks the Agent step for invalid profile identifiers and keeps unrelated saves unblocked', async () => {
    const channel = channelFixture();
    const view = (section: EditorSection) => (
      <ChannelStudio channel={channel} section={section} onDone={vi.fn()} denied={vi.fn()} />
    );
    const { rerender, unmount } = render(view({ kind: 'consumer', id: 'default' }));

    fireEvent.change(screen.getByLabelText('Agent configuration name'), {
      target: { value: '   ' },
    });
    expect(screen.getByRole('button', { name: 'Save agent settings' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Save consumer policy' })).toBeEnabled();

    rerender(view({ kind: 'channel' }));
    expect(screen.getByRole('button', { name: 'Save configuration' })).toBeEnabled();
    unmount();

    render(<ChannelStudio ownerSubject="local-owner" onDone={vi.fn()} denied={vi.fn()} />);
    enterStudioAgent();
    enterChannelField('Model', 'gpt-fixture');
    enterChannelField('Provider agent key', 'fixture-provider');

    fireEvent.change(screen.getByLabelText('Agent configuration name'), {
      target: { value: '   ' },
    });
    nextStudioStep();
    expect(screen.getByRole('heading', { name: 'Fix these fields to continue' })).toHaveFocus();
    fireEvent.change(screen.getByLabelText('Agent configuration name'), {
      target: { value: 'Channel agent' },
    });
    nextStudioStep();
    expect(screen.getByRole('button', { name: 'Create channel' })).toBeEnabled();
  });

  it('maps authoritative backend profile pointer refusals to human-readable field labels', async () => {
    const fetcher = vi.fn().mockResolvedValue(
      new Response(
        JSON.stringify({
          detail: '/profile/permission/service_scope/0: must not be empty or whitespace-only',
        }),
        { status: 400 },
      ),
    );
    vi.stubGlobal('fetch', fetcher);

    render(
      <ChannelStudio
        channel={channelFixture()}
        section={{ kind: 'consumer', id: 'default' }}
        onDone={vi.fn()}
        denied={vi.fn()}
      />,
    );

    await userEvent.click(screen.getByRole('button', { name: 'Save agent settings' }));
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Service scope 1: must not be empty or whitespace-only');
    expect(alert).not.toHaveTextContent('/profile/');
    expect(screen.getByLabelText('Service scope 1')).toHaveFocus();
  });
});
