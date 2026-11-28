import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { ready } from '../assets/brand/pixel/motions/ready/assets';
import { DraftBadge } from './BadgePreview';
import { LABELS } from './model';

const labels = Object.keys(LABELS) as (keyof typeof LABELS)[];

afterEach(() => {
  cleanup();
  document.body.removeAttribute('data-ds-dark-theme');
});

it.each(['light', 'dark'] as const)('uses the shared %s poster for every draft label', (theme) => {
  document.body.toggleAttribute('data-ds-dark-theme', theme === 'light');
  const { container } = render(
    <fieldset>
      {labels.map((label) => (
        <label key={label}>
          <input type="radio" value={label} />
          <DraftBadge label={label} theme={theme} />
        </label>
      ))}
    </fieldset>,
  );

  for (const label of labels) {
    const option = screen.getByRole('radio', { name: LABELS[label] }).closest('label')!;
    expect(option.querySelector('img')).toHaveAttribute('src', ready[theme].posters[32]);
    expect(within(option).queryByRole('img')).toBeNull();
  }
  expect(container.querySelectorAll('img')).toHaveLength(labels.length);
});

it('updates the auto preview when the application appearance changes', async () => {
  const { container } = render(<DraftBadge label="open_in_cma" theme="auto" />);
  expect(container.querySelector('img')).toHaveAttribute('src', ready.light.posters[32]);

  document.body.setAttribute('data-ds-dark-theme', '');

  await waitFor(() =>
    expect(container.querySelector('img')).toHaveAttribute('src', ready.dark.posters[32]),
  );
  expect(screen.getByText('Open in CMA')).toBeVisible();
});
