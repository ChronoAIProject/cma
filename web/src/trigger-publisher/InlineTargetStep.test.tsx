import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type TriggerInlineTarget } from '@cma/client';
import { TriggerWizard } from './TriggerWizard';
import { draft, publisherFixture } from './fixtures';
import { blankContent } from './model';

afterEach(() => vi.unstubAllGlobals());

function show(
  retainedImage?: TriggerInlineTarget['image'],
  agent?: TriggerInlineTarget['agent'],
  machine = false,
) {
  const content = blankContent();
  const inline = content.target.inline!;
  const target = {
    ...content.target,
    inline: {
      ...inline,
      image: retainedImage,
      agent: agent ?? inline.agent,
      ...(machine ? { machine_included: true } : {}),
    },
  };
  const document = {
    ...draft,
    draft: { ...content, target, presentation: draft.draft.presentation },
  };
  const fixture = publisherFixture(document);
  const wizard = (
    <TriggerWizard
      owner="fixture-owner"
      client={fixture.client}
      document={document}
      onChange={vi.fn()}
      onPublished={vi.fn()}
      onLock={vi.fn()}
      onSaved={vi.fn()}
    />
  );
  render(wizard);
  return fixture;
}

it('preserves a legacy Trigger image when saving metadata', async () => {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  const retained = {
    id: 'img_custom',
    version: 'build_one',
    reference: `registry.example/runtime@sha256:${'a'.repeat(64)}`,
  };
  const fixture = show(retained);
  const user = userEvent.setup();
  const desktop = screen.getByRole('checkbox', { name: 'Include a shared desktop' });
  expect(desktop).toBeDisabled();
  expect(desktop).toHaveAccessibleDescription(/fixed image/);
  expect(screen.queryByRole('button', { name: 'Image' })).not.toBeInTheDocument();
  await user.click(await screen.findByRole('button', { name: 'Next' }));
  await user.click(screen.getByRole('button', { name: 'Next' }));
  await user.clear(screen.getByLabelText('title'));
  await user.type(screen.getByLabelText('title'), 'Updated title');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await waitFor(() => expect(fixture.triggers.save).toHaveBeenCalledOnce());
  expect(fixture.triggers.save.mock.calls[0]?.[1].content.target.inline).toMatchObject({
    image: retained,
  });
  expect(fixture.triggers.save.mock.calls[0]?.[1].content.presentation.title).toBe('Updated title');
  expect(fetcher).not.toHaveBeenCalled();
});

it('saves the deployment default for new Trigger drafts', async () => {
  const fixture = show();
  const user = userEvent.setup();
  const model = await screen.findByRole('textbox', { name: 'Model' });
  await user.type(model, 'my-model');
  expect(screen.queryByRole('button', { name: 'Image' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await waitFor(() => expect(fixture.triggers.save).toHaveBeenCalledOnce());
  const inline = fixture.triggers.save.mock.calls[0]?.[1].content.target.inline;
  expect(inline?.image).toBeUndefined();
  expect(inline).not.toHaveProperty('machine_included');
  expect(inline?.agent.model).toBe('my-model');
});

it('selects a managed desktop by keyboard and reviews it before publication', async () => {
  const fixture = show();
  const user = userEvent.setup();
  const desktop = screen.getByRole('checkbox', { name: 'Include a shared desktop' });
  expect(desktop).not.toBeChecked();
  desktop.focus();
  await user.keyboard(' ');
  expect(desktop).toBeChecked();
  for (let step = 0; step < 4; step++) {
    await user.click(screen.getByRole('button', { name: 'Next' }));
  }
  expect(screen.getByText('Computer').nextElementSibling).toHaveTextContent('Shared desktop');
  expect(screen.queryByText('System default image')).not.toBeInTheDocument();
  await user.click(screen.getByRole('checkbox', { name: /Publish revision/ }));
  await user.click(screen.getByRole('button', { name: /Publish revision/ }));
  await waitFor(() => expect(fixture.triggers.publish).toHaveBeenCalledOnce());
  const target = fixture.triggers.save.mock.calls[0]?.[1].content.target.inline;
  expect(target?.machine_included).toBe(true);
  expect(target?.image).toBeUndefined();
});

it.each([true, false])('edits an existing desktop draft with desktop kept %s', async (keep) => {
  const fixture = show(undefined, undefined, true);
  const user = userEvent.setup();
  const desktop = screen.getByRole('checkbox', { name: 'Include a shared desktop' });
  expect(desktop).toBeChecked();
  if (!keep) await user.click(desktop);
  await user.type(screen.getByRole('textbox', { name: 'Model' }), 'updated');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await waitFor(() => expect(fixture.triggers.save).toHaveBeenCalledOnce());
  const target = fixture.triggers.save.mock.calls[0]?.[1].content.target.inline;
  if (keep) expect(target?.machine_included).toBe(true);
  else expect(target).not.toHaveProperty('machine_included');
});

it('keeps the selection on a desktop refusal and does not expose service errors', async () => {
  const fixture = show();
  fixture.triggers.save.mockRejectedValueOnce(
    new ApiError(422, 'Synthetic detail', 'trigger_machine_unavailable', undefined, undefined, {
      field: 'target.inline.machine_included',
    }),
  );
  const user = userEvent.setup();
  const desktop = screen.getByRole('checkbox', { name: 'Include a shared desktop' });
  await user.click(desktop);
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  expect(await screen.findByText(/A shared desktop is unavailable/)).toBeVisible();
  expect(desktop).toBeChecked();
  expect(desktop).toHaveFocus();
  expect(screen.queryByText('Synthetic detail')).not.toBeInTheDocument();
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
});

it('describes Model, announces whitespace errors and saves a cleared Model as the default', async () => {
  const fixture = show();
  const user = userEvent.setup();
  const model = screen.getByRole('textbox', { name: 'Model' });
  expect(model).toHaveAccessibleDescription('Leave blank to use the deployment default.');
  expect(model).toHaveAccessibleName('Model');
  fireEvent.change(model, { target: { value: '  ' } });
  const next = screen.getByRole('button', { name: 'Next' });
  next.focus();
  await user.keyboard('{Enter}');
  const error = 'Enter a model or leave it at the deployment default.';
  expect(screen.getByRole('alert')).toHaveTextContent(error);
  expect(model).toHaveAccessibleDescription(error);
  expect(model).toHaveAttribute('aria-invalid', 'true');
  expect(model).toHaveProperty('validationMessage', error);
  expect(model).toHaveFocus();
  expect(screen.getByRole('heading', { name: 'What it opens' })).toBeVisible();
  expect(fixture.triggers.save).not.toHaveBeenCalled();

  await user.clear(model);
  expect(model).not.toHaveAttribute('aria-invalid', 'true');
  expect(model).toHaveProperty('validationMessage', '');
  expect(model).toHaveAccessibleDescription('Leave blank to use the deployment default.');
  await user.click(next);
  expect(screen.getByRole('heading', { name: 'When someone clicks again' })).toHaveFocus();
  await user.click(screen.getByRole('radio', { name: 'Always start a new one' }));
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await waitFor(() => expect(fixture.triggers.save).toHaveBeenCalledOnce());
  const agent = fixture.triggers.save.mock.calls[0]?.[1].content.target.inline?.agent;
  expect(JSON.parse(JSON.stringify(agent))).not.toHaveProperty('model');
});

it.each([
  ['minimal', 'Minimal'],
  ['low', 'Low'],
  ['medium', 'Medium'],
  ['high', 'High'],
  ['x_high', 'Very high'],
] as const)(
  'reviews the effort label %s and submits the original wire setting',
  async (effort, label) => {
    const fixture = show();
    const user = userEvent.setup();
    const reasoning = screen.getByRole('button', { name: 'Reasoning effort' });
    await user.click(reasoning);
    expect(screen.getAllByRole('option').map((item) => item.textContent)).toEqual([
      'Minimal',
      'Low',
      'Medium',
      'High',
      'Very high',
    ]);
    await user.click(screen.getByRole('option', { name: label }));
    expect(reasoning).toHaveTextContent(label);
    const permission = screen.getByRole('button', { name: 'Permission level' });
    expect(permission).toHaveTextContent('Guarded');
    await user.click(permission);
    await user.click(screen.getByRole('option', { name: 'Autonomous' }));
    for (let index = 0; index < 4; index += 1) {
      await user.click(screen.getByRole('button', { name: 'Next' }));
    }
    expect(
      screen.getByText('Reasoning effort', { selector: 'dt' }).nextElementSibling,
    ).toHaveTextContent(label);
    expect(
      screen.getByText('Permission level', { selector: 'dt' }).nextElementSibling,
    ).toHaveTextContent('Autonomous');
    await user.click(screen.getByRole('button', { name: 'Save draft' }));
    await waitFor(() => expect(fixture.triggers.save).toHaveBeenCalledOnce());
    expect(fixture.triggers.save.mock.calls[0]?.[1].content.target.inline?.agent).toMatchObject({
      reasoning_effort: effort,
      permission_mode: 'autonomous',
    });
  },
);

it('keeps unknown settings readable on both steps without selecting a known option', async () => {
  // Inject unexpected values at the view boundary. The SDK enum is unchanged.
  const agent = {
    ...blankContent().target.inline!.agent,
    reasoning_effort: 'future_effort',
    permission_mode: 'future_permission',
  } as unknown as TriggerInlineTarget['agent'];
  show(undefined, agent);
  const user = userEvent.setup();
  expect(screen.getByRole('button', { name: 'Reasoning effort' })).toHaveTextContent(
    'Unknown reasoning effort',
  );
  expect(screen.getByRole('button', { name: 'Permission level' })).toHaveTextContent(
    'Unknown permission level',
  );
  for (let index = 0; index < 4; index += 1) {
    await user.click(screen.getByRole('button', { name: 'Next' }));
  }
  expect(
    screen.getByText('Reasoning effort', { selector: 'dt' }).nextElementSibling,
  ).toHaveTextContent('Unknown reasoning effort');
  expect(
    screen.getByText('Permission level', { selector: 'dt' }).nextElementSibling,
  ).toHaveTextContent('Unknown permission level');
  expect(screen.queryByText(/future_/)).not.toBeInTheDocument();
});
