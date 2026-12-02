import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import type { TriggerInlineTarget } from '@cma/client';
import { TriggerWizard } from './TriggerWizard';
import { draft, publisherFixture } from './fixtures';
import { blankContent } from './model';

afterEach(() => vi.unstubAllGlobals());

function show(retainedImage?: TriggerInlineTarget['image'], agent?: TriggerInlineTarget['agent']) {
  const content = blankContent();
  const inline = content.target.inline!;
  const target = {
    ...content.target,
    inline: { ...inline, image: retainedImage, agent: agent ?? inline.agent },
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
  expect(inline?.agent.model).toBe('my-model');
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
    expect(screen.getAllByRole('menuitemradio').map((item) => item.textContent)).toEqual([
      'Minimal',
      'Low',
      'Medium',
      'High',
      'Very high',
    ]);
    await user.click(screen.getByRole('menuitemradio', { name: label }));
    expect(reasoning).toHaveTextContent(label);
    const permission = screen.getByRole('button', { name: 'Permission level' });
    expect(permission).toHaveTextContent('Guarded');
    await user.click(permission);
    await user.click(screen.getByRole('menuitemradio', { name: 'Autonomous' }));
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
