import { screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import { expect, it } from 'vitest';
import { ValidatedNumberInput } from './ValidatedNumberInput';

it('validates initial values and changing constraints using native validity', () => {
  const field = (value: number, min: number) => (
    <ValidatedNumberInput aria-label="Count" value={value} min={min} readOnly />
  );
  // Read-only controls are excluded from native constraint validation.
  const view = render(field(-1, 0));
  expect(screen.getByLabelText('Count')).toHaveAttribute('aria-invalid', 'false');
  view.rerender(<ValidatedNumberInput aria-label="Count" value={-1} min={0} onChange={() => {}} />);
  const input = screen.getByLabelText('Count') as HTMLInputElement;
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription(input.validationMessage);
  view.rerender(
    <ValidatedNumberInput aria-label="Count" value={-1} min={-2} onChange={() => {}} />,
  );
  expect(input).toHaveAttribute('aria-invalid', 'false');
});

it('preserves explicit server errors and permits fractional steps', () => {
  const view = render(
    <ValidatedNumberInput
      aria-label="Amount"
      value={1.5}
      step="any"
      error="Server refused"
      onChange={() => {}}
    />,
  );
  const input = screen.getByLabelText('Amount');
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription('Server refused');
  view.rerender(
    <ValidatedNumberInput aria-label="Amount" value={1.5} step="any" onChange={() => {}} />,
  );
  expect(input).toHaveAttribute('aria-invalid', 'false');
  expect(input).not.toHaveAttribute('aria-describedby');
});

it('supports external aggregate invalid state and aria-describedby association', () => {
  const view = render(
    <>
      <ValidatedNumberInput
        aria-label="Seconds"
        value={0}
        min={0}
        max={59}
        invalid
        describedBy="group-error"
        onChange={() => {}}
      />
      <p id="group-error">Combined threshold must be at least 60 seconds.</p>
    </>,
  );
  const input = screen.getByLabelText('Seconds');
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription('Combined threshold must be at least 60 seconds.');
  view.rerender(
    <>
      <ValidatedNumberInput aria-label="Seconds" value={0} min={0} max={59} onChange={() => {}} />
      <p id="group-error">Combined threshold must be at least 60 seconds.</p>
    </>,
  );
  expect(input).toHaveAttribute('aria-invalid', 'false');
  expect(input).not.toHaveAttribute('aria-describedby');
});

it('updates a persistent live region when a focused number becomes invalid and is corrected', () => {
  const field = (value: number) => (
    <ValidatedNumberInput
      aria-label="Count"
      value={value}
      min={0}
      onChange={() => {}}
      announceErrors
    />
  );
  const view = render(field(1));
  const input = screen.getByRole('spinbutton', { name: 'Count' }) as HTMLInputElement;
  const announcement = screen.getByRole('status');
  expect(announcement).toHaveAttribute('aria-live', 'polite');
  expect(announcement).toBeEmptyDOMElement();

  input.focus();
  view.rerender(field(-1));
  expect(input).toHaveFocus();
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription(input.validationMessage);
  expect(screen.getByRole('status')).toBe(announcement);
  expect(announcement).toHaveTextContent(input.validationMessage);

  view.rerender(field(0));
  expect(input).toHaveAttribute('aria-invalid', 'false');
  expect(input).not.toHaveAttribute('aria-describedby');
  expect(announcement).toBeEmptyDOMElement();
});
