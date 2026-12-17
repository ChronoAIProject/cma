import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it } from 'vitest';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { DraftBadge } from './BadgePreview';
import { LABELS } from './model';

const labels = Object.keys(LABELS) as (keyof typeof LABELS)[];

afterEach(() => {
  cleanup();
  document.body.removeAttribute('data-ds-dark-theme');
});

it.each(['light', 'dark'] as const)('shows the public %s mark and a draft status', (theme) => {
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
    const radio = screen.getByRole('radio', { name: LABELS[label] });
    const option = radio.closest('label')!;
    expect(within(option).getByText('Draft')).toBeVisible();
    expect(option.querySelector('image')).toHaveAttribute('href', pixelBrand.mark[theme]);
    expect(within(option).queryByRole('img')).toBeNull();
  }
  expect(container.querySelectorAll('image')).toHaveLength(labels.length);
});

it('updates the auto preview when the application appearance changes', async () => {
  const { container } = render(<DraftBadge label="open_in_cma" theme="auto" />);
  expect(container.querySelector('image')).toHaveAttribute('href', pixelBrand.mark.light);

  document.body.setAttribute('data-ds-dark-theme', '');

  await waitFor(() =>
    expect(container.querySelector('image')).toHaveAttribute('href', pixelBrand.mark.dark),
  );
  expect(container.querySelector('svg text')).toHaveTextContent('Open in CMA');
});
