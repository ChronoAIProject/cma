import { openSettingsEditors } from '../test/settingsTestSupport';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { ApiError } from '@cma/client';
import { PlatformSettings } from './PlatformSettings';
import { Operations } from './Operations';
import { operatorClient, settings, stored } from './testFixtures';
import { testBudget } from '../test/spendTestFixtures';

function setup() {
  const client = operatorClient();
  const budget = structuredClone(testBudget);
  budget.owners = [
    { owner: 'fixture-owner', policy: { ...budget.default_policy!, turn_limit: 60 } },
  ];
  const initial = {
    ...stored,
    model_budget_writes_available: true,
    settings: { ...settings, model_budget: budget },
  };
  client.admin.readSettings.mockResolvedValue(initial);
  client.admin.replaceSettings.mockImplementation(async (body) => ({
    revision: body.expected_revision + 1,
    settings: body.settings,
    model_budget_writes_available: true,
  }));
  return { client, budget, initial, user: userEvent.setup() };
}
const change = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const save = () => screen.getByRole('button', { name: 'Save settings' });

describe('admin spend controls', () => {
  it.each(['Etc/Unknown', 'Asia/Singapore', 'Factory'])(
    'saves a numeric cap edit while preserving the saved timezone %s',
    async (day_timezone) => {
      const { client, budget, initial, user } = setup();
      budget.default_policy = { ...budget.default_policy!, day_timezone };
      render(<PlatformSettings client={client} />);
      await openSettingsEditors();
      change('Per-turn cap (accounting units)', '80');
      await user.click(save());
      expect(client.admin.replaceSettings).toHaveBeenCalledTimes(1);
      expect(client.admin.replaceSettings).toHaveBeenCalledWith(
        {
          expected_revision: initial.revision,
          settings: {
            ...initial.settings,
            model_budget: {
              ...budget,
              default_policy: { ...budget.default_policy, turn_limit: 80 },
            },
          },
        },
        { signal: expect.any(AbortSignal) },
      );
      await screen.findByText('Settings saved at revision 5.');
    },
  );
  it.each(['Day-boundary timezone (IANA)', 'Owner override 1: Day-boundary timezone (IANA)'])(
    'blocks the retired US/Pacific-New alias in %s before saving',
    async (label) => {
      const { client, user } = setup();
      render(<PlatformSettings client={client} />);
      await openSettingsEditors();
      change(label, 'US/Pacific-New');
      await user.click(save());
      expect(client.admin.replaceSettings).not.toHaveBeenCalled();
      expect(screen.getByLabelText(label)).toHaveAttribute('aria-invalid', 'true');
      expect(screen.getByLabelText(label)).toHaveAccessibleDescription(
        'Enter a valid IANA timezone name.',
      );
    },
  );
  it('saves configured units with the loaded revision and preserves policies when disabled', async () => {
    const { client, budget, initial, user } = setup();
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    const enabled = await screen.findByLabelText('Enable spend controls');
    expect(enabled).not.toBeChecked();
    expect(screen.getByLabelText('Day-boundary timezone (IANA)')).toHaveValue('Asia/Singapore');
    expect(screen.getAllByText('1 configured').length).toBeGreaterThan(0);
    await user.click(enabled);
    change('Per-turn cap (accounting units)', '80');
    await user.click(save());
    await screen.findByText('Settings saved at revision 5.');
    const policy = {
      ...budget,
      enabled: true,
      default_policy: { ...budget.default_policy!, turn_limit: 80 },
    };
    expect(client.admin.replaceSettings).toHaveBeenLastCalledWith(
      {
        expected_revision: 4,
        settings: { ...initial.settings, model_budget: policy },
      },
      { signal: expect.any(AbortSignal) },
    );
    await user.click(enabled);
    await user.click(save());
    await screen.findByText('Settings saved at revision 6.');
    expect(client.admin.replaceSettings).toHaveBeenLastCalledWith(
      {
        expected_revision: 5,
        settings: { ...initial.settings, model_budget: { ...policy, enabled: false } },
      },
      { signal: expect.any(AbortSignal) },
    );
    expect(client.admin.listActivity).not.toHaveBeenCalled();
  });
  it('refuses precision loss and cross-field validation before writing', async () => {
    const { client, user } = setup();
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    await screen.findByLabelText('Enable spend controls');
    change('Platform period cap (accounting units)', '9007199254740991.1');
    change('Per-turn cap (accounting units)', '1001');
    await user.click(save());
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(screen.getByLabelText('Platform period cap (accounting units)')).toHaveAttribute(
      'aria-invalid',
      'true',
    );
    expect(screen.getByText('The turn cap must not exceed the daily cap.')).toBeInTheDocument();
  });
  it('starts empty policies without inventing amounts, percentages or a timezone', async () => {
    const { client, user } = setup();
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      settings: { ...settings, model_budget: { enabled: false, owners: [] } },
    });
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    await user.click(await screen.findByLabelText('Enable spend controls'));
    await user.click(save());
    expect(await screen.findByRole('alert')).toHaveTextContent('Enabling requires');
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Configure platform period' }));
    await user.click(screen.getByRole('button', { name: 'Configure default owner policy' }));
    expect(screen.getByLabelText('Platform period cap (accounting units)')).toHaveValue('');
    expect(screen.getByLabelText('Warning threshold (%)')).toHaveValue('');
    expect(screen.getByLabelText('Day-boundary timezone (IANA)')).toHaveValue('');
  });
  it.each([409, 503])(
    'retains a draft after %s and requires explicit review using the new revision',
    async (status) => {
      const { client, budget, initial, user } = setup();
      const nextBudget = {
        ...budget,
        owners: [...budget.owners, { owner: 'second-fixture', policy: budget.default_policy! }],
        platform: { ...budget.platform!, warning_percent: 50 },
      };
      const current = {
        revision: 8,
        model_budget_writes_available: true,
        settings: {
          ...initial.settings,
          retention: { agent_log_days: 45 },
          model_budget: nextBudget,
        },
      };
      client.admin.readSettings.mockResolvedValueOnce(initial).mockResolvedValue(current);
      client.admin.replaceSettings.mockRejectedValueOnce(
        new ApiError(status, 'Save refused', status === 409 ? 'settings_conflict' : 'unavailable'),
      );
      render(<PlatformSettings client={client} />);
      await openSettingsEditors();
      await screen.findByLabelText('Enable spend controls');
      change('Per-turn cap (accounting units)', '80');
      await user.click(save());
      await screen.findByText(/The current revision is 8/);
      expect(save()).toBeDisabled();
      expect(screen.getByLabelText('Per-turn cap (accounting units)')).toHaveValue('80');
      expect(client.admin.replaceSettings).toHaveBeenCalledTimes(1);
      await user.click(screen.getByRole('button', { name: 'Review retained draft' }));
      expect(screen.getByLabelText('Warning threshold (%)')).toHaveValue('50');
      await user.click(save());
      await screen.findByText('Settings saved at revision 9.');
      expect(client.admin.replaceSettings).toHaveBeenLastCalledWith(
        {
          expected_revision: 8,
          settings: {
            ...current.settings,
            model_budget: {
              ...nextBudget,
              default_policy: { ...budget.default_policy!, turn_limit: 80 },
            },
          },
        },
        { signal: expect.any(AbortSignal) },
      );
    },
  );
  it('retains a conflicted draft when the current server no longer has this contract', async () => {
    const { client, initial, user } = setup();
    client.admin.readSettings
      .mockResolvedValueOnce(initial)
      .mockResolvedValue({ ...stored, revision: 9 });
    client.admin.replaceSettings.mockRejectedValueOnce(
      new ApiError(409, 'Conflict', 'settings_conflict'),
    );
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    await user.click(await screen.findByLabelText('Enable spend controls'));
    await user.click(save());
    await screen.findByText(/The current server no longer exposes/);
    expect(screen.getByRole('button', { name: 'Review retained draft' })).toBeDisabled();
    expect(save()).toBeDisabled();
    await user.click(screen.getByRole('button', { name: 'Load current values' }));
    expect(screen.queryByLabelText('Enable spend controls')).not.toBeInTheDocument();
    expect(
      screen.getAllByText(/This server does not expose the supported spend-controls configuration/)
        .length,
    ).toBeGreaterThan(0);
  });
  it.each([403, 422, 429])(
    'shows an explicit %s refusal without a saved notice or automatic retry',
    async (status) => {
      const { client, user } = setup();
      client.admin.replaceSettings.mockRejectedValue(
        new ApiError(
          status,
          'Server refused the update',
          status === 422 ? 'invalid_request' : undefined,
        ),
      );
      render(<PlatformSettings client={client} />);
      await openSettingsEditors();
      await user.click(await screen.findByLabelText('Enable spend controls'));
      await user.click(save());
      await screen.findByRole('alert');
      await waitFor(() => expect(save()).toBeEnabled());
      expect(screen.queryByText(/Settings saved/)).not.toBeInTheDocument();
      expect(client.admin.replaceSettings).toHaveBeenCalledTimes(1);
      expect(screen.getByLabelText('Enable spend controls')).toBeChecked();
    },
  );
  it('disables edits while a save is pending', async () => {
    const { client, user, initial } = setup();
    let finish!: (value: typeof initial) => void;
    client.admin.replaceSettings.mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    render(<PlatformSettings client={client} />);
    await openSettingsEditors();
    await screen.findByLabelText('Enable spend controls');
    await user.click(save());
    expect(screen.getByLabelText('Per-turn cap (accounting units)')).toBeDisabled();
    expect(screen.getByLabelText('Enable spend controls')).toBeDisabled();
    await act(async () => finish(initial));
  });
  it('does not expose spend configuration to an Operations reader without ConfigurePlatform', async () => {
    const { client } = setup();
    render(<Operations client={client} capabilities={['read_activity_log']} />);
    await screen.findByRole('region', { name: 'Operator activity' });
    expect(screen.queryByRole('tab', { name: 'Platform Settings' })).not.toBeInTheDocument();
    expect(screen.queryByText('Spend controls')).not.toBeInTheDocument();
    expect(client.admin.readSettings).not.toHaveBeenCalled();
  });
  it('cancels an unconfigured platform period draft without losing unrelated settings drafts', async () => {
    const { client, user } = setup();
    const unconfiguredBudget = { enabled: false, owners: [] };
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      settings: { ...settings, model_budget: unconfiguredBudget },
    });
    render(<PlatformSettings client={client} />);
    const platformCard = await screen.findByRole('region', { name: 'Platform period' });
    const retentionCard = screen.getByRole('region', { name: 'Agent log retention' });

    expect(within(platformCard).getByText('Not configured')).toBeVisible();
    await user.click(within(platformCard).getByRole('button', { name: 'Edit Platform period' }));
    await user.click(
      within(platformCard).getByRole('button', { name: 'Configure platform period' }),
    );
    const capInput = within(platformCard).getByLabelText('Platform period cap (accounting units)');
    expect(capInput).toHaveFocus();
    change('Platform period cap (accounting units)', '10000');
    change('Period start (inclusive, UTC)', '2026-12-01T00:00:00Z');
    await act(async () => {
      fireEvent.submit(save().closest('form')!);
    });
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(within(platformCard).getByLabelText('Warning threshold (%)')).toHaveAttribute(
      'aria-invalid',
      'true',
    );

    await user.click(
      within(retentionCard).getByRole('button', { name: 'Edit Agent log retention' }),
    );
    const retentionInput = within(retentionCard).getByLabelText('Agent log retention (days)');
    fireEvent.change(retentionInput, { target: { value: '45' } });

    await user.click(within(platformCard).getByRole('button', { name: 'Cancel Platform period' }));
    const editPlatform = within(platformCard).getByRole('button', {
      name: 'Edit Platform period',
    });
    expect(editPlatform).toHaveFocus();
    expect(within(platformCard).getByText('Not configured')).toBeVisible();
    expect(
      within(platformCard).queryByLabelText('Platform period cap (accounting units)'),
    ).not.toBeInTheDocument();
    expect(within(platformCard).queryByRole('button', { name: /^Cancel/ })).not.toBeInTheDocument();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(retentionInput).toHaveValue(45);

    await user.click(editPlatform);
    expect(
      within(platformCard).getByRole('button', { name: 'Configure platform period' }),
    ).toBeVisible();

    await user.click(save());
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...settings,
          retention: { agent_log_days: 45 },
          model_budget: unconfiguredBudget,
        },
      },
      { signal: expect.any(AbortSignal) },
    );
  });
  it('dismisses an unconfigured platform period draft with Escape and clears dirty state', async () => {
    const { client, user } = setup();
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      settings: { ...settings, model_budget: { enabled: false, owners: [] } },
    });
    render(<PlatformSettings client={client} />);
    const platformCard = await screen.findByRole('region', { name: 'Platform period' });

    await user.click(within(platformCard).getByRole('button', { name: 'Edit Platform period' }));
    await user.keyboard('{Escape}');
    expect(
      within(platformCard).getByRole('button', { name: 'Edit Platform period' }),
    ).toHaveFocus();

    await user.click(within(platformCard).getByRole('button', { name: 'Edit Platform period' }));
    await user.click(
      within(platformCard).getByRole('button', { name: 'Configure platform period' }),
    );
    await user.keyboard('{Escape}');
    expect(
      within(platformCard).getByRole('button', { name: 'Edit Platform period' }),
    ).toHaveFocus();
    expect(within(platformCard).getByText('Not configured')).toBeVisible();

    await user.click(within(platformCard).getByRole('button', { name: 'Edit Platform period' }));
    await user.click(
      within(platformCard).getByRole('button', { name: 'Configure platform period' }),
    );
    await user.type(
      within(platformCard).getByLabelText('Platform period cap (accounting units)'),
      '5000',
    );
    await user.keyboard('{Escape}');
    expect(
      within(platformCard).getByRole('button', { name: 'Edit Platform period' }),
    ).toHaveFocus();
    expect(
      within(platformCard).queryByLabelText('Platform period cap (accounting units)'),
    ).not.toBeInTheDocument();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
    await waitFor(() => expect(client.admin.readSettings).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/Your draft is retained/)).not.toBeInTheDocument();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
  });
  it('keeps an existing configured platform period intact on Escape and saves edits cleanly', async () => {
    const { client, budget, initial, user } = setup();
    render(<PlatformSettings client={client} />);
    const platformCard = await screen.findByRole('region', { name: 'Platform period' });

    await user.click(within(platformCard).getByRole('button', { name: 'Edit Platform period' }));
    expect(within(platformCard).queryByRole('button', { name: /^Cancel/ })).not.toBeInTheDocument();
    const capInput = within(platformCard).getByLabelText('Platform period cap (accounting units)');
    expect(capInput).toHaveValue(String(budget.platform!.period_cap));

    await user.clear(capInput);
    await user.type(capInput, '12000');
    await user.keyboard('{Escape}');
    expect(capInput).toBeVisible();
    expect(capInput).toHaveValue('12000');

    await user.click(save());
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...initial.settings,
          model_budget: {
            ...budget,
            platform: { ...budget.platform!, period_cap: 12000 },
          },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
  });
});
