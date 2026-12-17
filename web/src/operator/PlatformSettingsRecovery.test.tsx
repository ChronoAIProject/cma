import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { ApiError } from '@cma/client';
import { PlatformSettings } from './PlatformSettings';
import { operatorClient, settings, stored } from './testFixtures';
import { testBudget } from '../test/spendTestFixtures';
import { ownerAmounts } from './spendBudget';

function setup({
  autoPauseEnabled = false,
  measuredVisible,
  owners = [],
  requestModels = [],
  omitRequestModels = false,
}: {
  readonly autoPauseEnabled?: boolean;
  readonly measuredVisible?: boolean;
  readonly owners?: NonNullable<typeof testBudget.owners>;
  readonly requestModels?: NonNullable<typeof testBudget.request_models>;
  readonly omitRequestModels?: boolean;
} = {}) {
  const client = operatorClient();
  const budget = {
    ...structuredClone(testBudget),
    owners: structuredClone(owners),
    ...(omitRequestModels ? {} : { request_models: structuredClone(requestModels) }),
  };
  const initialSettings = {
    ...settings,
    inactivity: autoPauseEnabled
      ? { auto_pause_enabled: true, pause_after_seconds: 900 }
      : { ...settings.inactivity },
    ...(measuredVisible === undefined
      ? {}
      : { usage_reporting: { measured_visible: measuredVisible } }),
    model_budget: budget,
  };
  const initial = {
    ...stored,
    model_budget_writes_available: true,
    model_request_budget_writes_available: true,
    platform_spend_writes_available: true,
    settings: initialSettings,
  };
  client.admin.readSettings.mockResolvedValue(initial);
  client.admin.replaceSettings.mockImplementation(async (body) => ({
    ...initial,
    revision: body.expected_revision + 1,
    settings: body.settings,
  }));
  return { client, initial, budget, user: userEvent.setup() };
}

const saveButton = () => screen.getByRole('button', { name: 'Save settings' });

describe('platform settings collection editor recovery (#4950)', () => {
  it('cancels Owner overrides and Request models from empty and last-row states while retaining focus in the card and preserving unrelated drafts', async () => {
    const { client, initial, user } = setup({ omitRequestModels: true });
    render(<PlatformSettings client={client} />);

    const ownersCard = await screen.findByRole('region', { name: 'Owner overrides' });
    const modelsCard = screen.getByRole('region', { name: 'Request models' });
    const retentionCard = screen.getByRole('region', { name: 'Agent log retention' });

    // Create an unrelated draft that must survive both collection cancellations.
    await user.click(
      within(retentionCard).getByRole('button', { name: 'Edit Agent log retention' }),
    );
    const retentionInput = within(retentionCard).getByLabelText('Agent log retention (days)');
    fireEvent.change(retentionInput, { target: { value: '45' } });

    // Owner overrides: empty state exposes accessible Cancel button and restores Edit focus.
    await user.click(within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' }));
    const cancelOwners = within(ownersCard).getByRole('button', {
      name: 'Cancel Owner overrides',
    });
    expect(cancelOwners).toHaveTextContent(/^Cancel$/);
    await user.click(cancelOwners);
    const editOwners = within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' });
    expect(editOwners).toHaveFocus();
    expect(within(ownersCard).getByText('None')).toBeVisible();

    // Owner overrides: Add two rows, remove first (focus moves to remaining row), remove final (focus moves to Add, never body), then Escape restores Edit + focus.
    await user.click(editOwners);
    await user.click(within(ownersCard).getByRole('button', { name: 'Add owner override' }));
    expect(within(ownersCard).getByLabelText('Owner override 1: owner ID')).toHaveFocus();
    await user.click(within(ownersCard).getByRole('button', { name: 'Add owner override' }));
    expect(within(ownersCard).getByLabelText('Owner override 2: owner ID')).toHaveFocus();

    await user.click(within(ownersCard).getByRole('button', { name: 'Remove owner override 1' }));
    expect(within(ownersCard).getByLabelText('Owner override 1: owner ID')).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);

    await user.click(within(ownersCard).getByRole('button', { name: 'Remove owner override 1' }));
    const addOwner = within(ownersCard).getByRole('button', { name: 'Add owner override' });
    expect(addOwner).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);
    expect(
      within(ownersCard).getByRole('button', { name: 'Cancel Owner overrides' }),
    ).toBeVisible();

    await user.keyboard('{Escape}');
    expect(within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' })).toHaveFocus();
    expect(within(ownersCard).queryByRole('button', { name: 'Add owner override' })).toBeNull();
    expect(retentionInput).toHaveValue(45);

    // Request models: empty state Escape recovery, then Add -> Remove last row (focus -> Add) -> Cancel button restores Edit + focus.
    await user.click(within(modelsCard).getByRole('button', { name: 'Edit Request models' }));
    const cancelModels = within(modelsCard).getByRole('button', {
      name: 'Cancel Request models',
    });
    expect(cancelModels).toHaveTextContent(/^Cancel$/);
    await user.keyboard('{Escape}');
    const editModels = within(modelsCard).getByRole('button', { name: 'Edit Request models' });
    expect(editModels).toHaveFocus();

    await user.click(editModels);
    await user.click(within(modelsCard).getByRole('button', { name: 'Add request model' }));
    expect(within(modelsCard).getByLabelText('Request model 1: model name')).toHaveFocus();
    await user.click(within(modelsCard).getByRole('button', { name: 'Remove request model 1' }));
    const addModel = within(modelsCard).getByRole('button', { name: 'Add request model' });
    expect(addModel).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);
    expect(within(modelsCard).getByRole('button', { name: 'Cancel Request models' })).toBeVisible();

    await user.click(within(modelsCard).getByRole('button', { name: 'Cancel Request models' }));
    expect(within(modelsCard).getByRole('button', { name: 'Edit Request models' })).toHaveFocus();
    expect(within(modelsCard).queryByRole('button', { name: 'Add request model' })).toBeNull();
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();

    // Unrelated draft survives intact and saves cleanly with omitted request_models preserved.
    expect(retentionInput).toHaveValue(45);
    await user.click(saveButton());
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...initial.settings,
          retention: { agent_log_days: 45 },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
  });

  it('clears collection validation errors and restores persisted rows without touching sibling collection drafts', async () => {
    const persistedOwner = {
      owner: 'persisted-owner',
      policy: { ...testBudget.default_policy!, turn_limit: 70 },
    };
    const { client, initial, user } = setup({
      owners: [persistedOwner],
      requestModels: [{ model: 'persisted-model', input_overhead_tokens: 12 }],
    });
    render(<PlatformSettings client={client} />);

    const ownersCard = await screen.findByRole('region', { name: 'Owner overrides' });
    const modelsCard = screen.getByRole('region', { name: 'Request models' });

    await user.click(within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' }));
    await user.click(within(ownersCard).getByRole('button', { name: 'Add owner override' }));

    await user.click(within(modelsCard).getByRole('button', { name: 'Edit Request models' }));
    await user.click(within(modelsCard).getByRole('button', { name: 'Add request model' }));
    fireEvent.change(within(modelsCard).getByLabelText('Request model 2: model name'), {
      target: { value: 'draft-model' },
    });
    fireEvent.change(
      within(modelsCard).getByLabelText('Request model 2: input overhead (tokens)'),
      { target: { value: '24' } },
    );

    // Submitting with blank Owner override 2 triggers owner validation errors.
    await user.click(saveButton());
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
    expect(within(ownersCard).getByLabelText('Owner override 2: owner ID')).toHaveAttribute(
      'aria-invalid',
      'true',
    );

    // Cancelling Owner overrides restores persistedOwner, clears owner errors, and keeps Request models draft.
    await user.click(within(ownersCard).getByRole('button', { name: 'Cancel Owner overrides' }));
    expect(within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' })).toHaveFocus();
    expect(within(modelsCard).getByLabelText('Request model 2: model name')).toHaveValue(
      'draft-model',
    );

    await user.click(saveButton());
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...initial.settings,
          model_budget: {
            ...initial.settings.model_budget,
            owners: [persistedOwner],
            request_models: [
              { model: 'persisted-model', input_overhead_tokens: 12 },
              { model: 'draft-model', input_overhead_tokens: 24 },
            ],
          },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
  });

  it('clears dirty state after cancelling Request models when persisted list was omitted', async () => {
    const { client, user } = setup({ omitRequestModels: true });
    client.admin.readSettings.mockResolvedValue({
      ...stored,
      model_budget_writes_available: true,
      model_request_budget_writes_available: true,
      platform_spend_writes_available: false,
      settings: {
        ...settings,
        model_budget: { ...structuredClone(testBudget), owners: [] },
      },
    });
    render(<PlatformSettings client={client} />);

    const modelsCard = await screen.findByRole('region', { name: 'Request models' });
    await user.click(within(modelsCard).getByRole('button', { name: 'Edit Request models' }));
    await user.click(within(modelsCard).getByRole('button', { name: 'Add request model' }));
    await user.click(within(modelsCard).getByRole('button', { name: 'Remove request model 1' }));
    await user.keyboard('{Escape}');

    await user.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
    await waitFor(() => expect(client.admin.readSettings).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/Your draft is retained/)).not.toBeInTheDocument();
  });

  it('retains a valid owner draft after removing one of two rows and saving', async () => {
    const { client, user } = setup();
    render(<PlatformSettings client={client} />);

    const ownersCard = await screen.findByRole('region', { name: 'Owner overrides' });
    await user.click(within(ownersCard).getByRole('button', { name: 'Edit Owner overrides' }));
    await user.click(within(ownersCard).getByRole('button', { name: 'Add owner override' }));
    await user.click(within(ownersCard).getByRole('button', { name: 'Add owner override' }));

    fireEvent.change(within(ownersCard).getByLabelText('Owner override 2: owner ID'), {
      target: { value: 'kept-owner' },
    });
    for (const [field, label] of Object.entries(ownerAmounts)) {
      fireEvent.change(within(ownersCard).getByLabelText(`Owner override 2: ${label}`), {
        target: { value: String(testBudget.default_policy![field as keyof typeof ownerAmounts]) },
      });
    }
    fireEvent.change(
      within(ownersCard).getByLabelText('Owner override 2: Day-boundary timezone (IANA)'),
      { target: { value: testBudget.default_policy!.day_timezone } },
    );

    await user.click(within(ownersCard).getByRole('button', { name: 'Remove owner override 1' }));
    expect(within(ownersCard).getByLabelText('Owner override 1: owner ID')).toHaveFocus();
    expect(within(ownersCard).getByLabelText('Owner override 1: owner ID')).toHaveValue(
      'kept-owner',
    );
  });
});

describe('platform settings scalar editor recovery (#4953)', () => {
  it('exposes unique Label-in-Name Cancel actions and restores Edit focus for every scalar setting card', async () => {
    const { client, user } = setup();
    render(<PlatformSettings client={client} />);
    await screen.findByRole('navigation', { name: 'Settings overview' });

    const scalarTitles = [
      'Spend controls',
      'Automatic pause',
      'Idle threshold',
      'Measured usage',
      'Agent log retention',
      'Sandboxes per user',
      'Visitor Sandboxes',
      'Visitor launches per day',
      'Triggers',
      'Trigger orchestration',
    ] as const;

    for (const title of scalarTitles) {
      const card = screen.getByRole('region', { name: title });
      await user.click(within(card).getByRole('button', { name: `Edit ${title}` }));
    }

    const cancelButtons = screen.getAllByRole('button', { name: /^Cancel / });
    const names = cancelButtons.map((button) => button.getAttribute('aria-label') ?? '');
    expect(names).toEqual(scalarTitles.map((title) => `Cancel ${title}`));
    expect(new Set(names).size).toBe(scalarTitles.length);
    for (const button of cancelButtons) {
      expect(button).toHaveTextContent(/^Cancel$/);
      expect(button.getAttribute('aria-label')!.startsWith('Cancel ')).toBe(true);
    }

    for (const title of scalarTitles) {
      const card = screen.getByRole('region', { name: title });
      await user.click(within(card).getByRole('button', { name: `Cancel ${title}` }));
      expect(within(card).getByRole('button', { name: `Edit ${title}` })).toHaveFocus();
    }
    expect(client.admin.replaceSettings).not.toHaveBeenCalled();
  });

  it('isolates Escape and Cancel across open Automatic pause, Idle threshold, and Measured usage drafts and re-enables save on invalid threshold cancel', async () => {
    const { client, initial, user } = setup({ autoPauseEnabled: true });
    render(<PlatformSettings client={client} />);

    const autoPauseCard = await screen.findByRole('region', { name: 'Automatic pause' });
    const idleCard = screen.getByRole('region', { name: 'Idle threshold' });
    const measuredCard = screen.getByRole('region', { name: 'Measured usage' });

    await user.click(within(autoPauseCard).getByRole('button', { name: 'Edit Automatic pause' }));
    await user.click(within(idleCard).getByRole('button', { name: 'Edit Idle threshold' }));
    await user.click(within(measuredCard).getByRole('button', { name: 'Edit Measured usage' }));

    // Edit all three simultaneously, setting Idle threshold to an invalid 0h 0m 0s so Save disables.
    const measuredCheckbox = within(measuredCard).getByRole('checkbox', {
      name: 'Show measured usage',
    });
    await user.click(measuredCheckbox);
    expect(measuredCheckbox).toBeChecked();

    const minutesInput = within(idleCard).getByLabelText('Pause after minutes');
    await user.click(minutesInput);
    fireEvent.change(minutesInput, { target: { value: '0' } });
    expect(saveButton()).toBeDisabled();

    // Press Escape inside Idle threshold: ONLY Idle threshold cancels and restores Edit focus; Save re-enables!
    await user.keyboard('{Escape}');
    expect(within(idleCard).getByRole('button', { name: 'Edit Idle threshold' })).toHaveFocus();
    expect(within(idleCard).queryByLabelText('Pause after minutes')).toBeNull();
    expect(saveButton()).toBeEnabled();
    expect(
      within(autoPauseCard).getByRole('checkbox', { name: 'Enable auto pause' }),
    ).toBeChecked();
    expect(measuredCheckbox).toBeChecked();

    // Toggle Automatic pause off, then cancel Measured usage via Cancel button: ONLY Measured usage cancels.
    const autoPauseCheckbox = within(autoPauseCard).getByRole('checkbox', {
      name: 'Enable auto pause',
    });
    await user.click(autoPauseCheckbox);
    expect(autoPauseCheckbox).not.toBeChecked();

    await user.click(within(measuredCard).getByRole('button', { name: 'Cancel Measured usage' }));
    expect(within(measuredCard).getByRole('button', { name: 'Edit Measured usage' })).toHaveFocus();
    expect(within(measuredCard).queryByRole('checkbox')).toBeNull();
    expect(autoPauseCheckbox).not.toBeChecked();

    // Save persists ONLY Automatic pause while Idle threshold (900) and omitted usage_reporting stay clean.
    await user.click(saveButton());
    await screen.findByText('Settings saved at revision 5.');
    expect(client.admin.replaceSettings).toHaveBeenCalledWith(
      {
        expected_revision: 4,
        settings: {
          ...initial.settings,
          inactivity: { auto_pause_enabled: false, pause_after_seconds: 900 },
        },
      },
      { signal: expect.any(AbortSignal) },
    );
    expect(client.admin.replaceSettings.mock.calls[0]![0].settings).not.toHaveProperty(
      'usage_reporting',
    );

    // Subsequent edit after save cancels back to revision 5 (false), not revision 4 (true).
    await user.click(autoPauseCheckbox);
    expect(autoPauseCheckbox).toBeChecked();
    await user.keyboard('{Escape}');
    const editAutoPause = within(autoPauseCard).getByRole('button', {
      name: 'Edit Automatic pause',
    });
    expect(editAutoPause).toHaveFocus();
    await user.click(editAutoPause);
    expect(
      within(autoPauseCard).getByRole('checkbox', { name: 'Enable auto pause' }),
    ).not.toBeChecked();
  });

  it('clears dirty state and server field errors when a scalar draft is cancelled', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    let rejectSave!: (reason: unknown) => void;
    client.admin.replaceSettings.mockReturnValueOnce(
      new Promise((_, reject) => {
        rejectSave = reject;
      }),
    );
    render(<PlatformSettings client={client} />);

    const limitCard = await screen.findByRole('region', { name: 'Sandboxes per user' });
    await user.click(within(limitCard).getByRole('button', { name: 'Edit Sandboxes per user' }));
    const limitInput = within(limitCard).getByLabelText('Sandboxes per user', {
      selector: 'input',
    });
    fireEvent.change(limitInput, { target: { value: '25' } });
    await user.click(saveButton());
    await act(async () =>
      rejectSave(
        new ApiError(400, 'Too many Sandboxes', 'invalid_request', 'req-2', undefined, {
          path: 'settings.limits.max_sandboxes_per_user',
        }),
      ),
    );
    await waitFor(() => expect(limitInput).toHaveAttribute('aria-invalid', 'true'));

    await user.click(within(limitCard).getByRole('button', { name: 'Cancel Sandboxes per user' }));
    const editLimit = within(limitCard).getByRole('button', { name: 'Edit Sandboxes per user' });
    expect(editLimit).toHaveFocus();
    await waitFor(() => expect(screen.queryByText('req-2')).not.toBeInTheDocument());

    await user.click(editLimit);
    const restoredInput = within(limitCard).getByLabelText('Sandboxes per user', {
      selector: 'input',
    });
    expect(restoredInput).toHaveValue(10);
    expect(restoredInput).toHaveAttribute('aria-invalid', 'false');
    await user.click(within(limitCard).getByRole('button', { name: 'Cancel Sandboxes per user' }));

    await user.click(screen.getByRole('button', { name: 'Refresh settings availability' }));
    await waitFor(() => expect(client.admin.readSettings).toHaveBeenCalledTimes(2));
    expect(screen.queryByText(/Your draft is retained/)).not.toBeInTheDocument();
  });
});
