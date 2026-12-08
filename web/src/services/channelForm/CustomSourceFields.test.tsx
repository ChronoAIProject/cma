import { useState } from 'react';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CustomSourceFields } from './CustomSourceFields';
import { NodeFields } from './NodeFields';
import { defaultSource, type Fields } from './model';

function Draft() {
  const [value, setValue] = useState(() => defaultSource('custom'));
  return <CustomSourceFields value={value} onChange={setValue} />;
}

it('keeps the required attachment error when an earlier producer is removed', () => {
  function Producers() {
    const [draft, setDraft] = useState<Fields>({
      sources: [
        defaultSource('telegram'),
        defaultSource('discord'),
        {
          ...defaultSource('custom'),
          attachments: { pointer: '/attachments', origins: [] },
        },
      ],
    });
    return (
      <NodeFields
        draft={draft}
        onChange={setDraft}
        credentials={{}}
        onCredentials={vi.fn()}
        section={{ kind: 'channel' }}
        create
        sourceCount={0}
        denied={vi.fn()}
      />
    );
  }
  render(<Producers />);
  const third = within(screen.getByRole('group', { name: 'Producer 3', hidden: true }));
  const path = third.getByLabelText('Attachment list path');
  fireEvent.change(path, { target: { value: '' } });
  fireEvent.blur(path);
  expect(path).toHaveAttribute('aria-invalid', 'true');
  fireEvent.click(screen.getByRole('button', { name: 'Remove producer 2', hidden: true }));
  const retained = within(
    screen.getByRole('group', { name: 'Producer 2', hidden: true }),
  ).getByLabelText('Attachment list path');
  expect(retained).toHaveValue('');
  expect(retained).toHaveAttribute('aria-invalid', 'true');
  expect(retained).toHaveAccessibleDescription(/Required.+Path inside event data/);
  fireEvent.change(retained, { target: { value: '/files' } });
  expect(retained).toBeValid();
});

it('explains a missing slash and clears the error when the attachment path is corrected', () => {
  render(<Draft />);
  fireEvent.click(screen.getByLabelText('Accept event attachments'));
  const path = screen.getByRole('textbox', { name: 'Attachment list path' });

  expect(path).toHaveValue('/attachments');
  fireEvent.change(path, { target: { value: 'nested/files' } });
  fireEvent.blur(path);
  expect(path).toBeInvalid();
  expect(path).toHaveAccessibleDescription(
    'Required. Path inside event data, for example /attachments. Start the attachment list path with /.',
  );

  fireEvent.change(path, { target: { value: '/nested/files' } });
  fireEvent.blur(path);
  expect(path).toBeValid();
  expect(path).toHaveAccessibleDescription(
    'Required. Path inside event data, for example /attachments.',
  );

  fireEvent.change(path, { target: { value: '' } });
  fireEvent.blur(path);
  expect(path).toBeInvalid();
  expect(path).toHaveAttribute('aria-invalid', 'true');
  expect(path).not.toHaveAccessibleDescription(/Start the attachment list path/);
});

function renderOrigin(origin: string) {
  render(
    <CustomSourceFields
      value={{
        auth: { type: 'hmac' },
        attachments: { pointer: '/attachments', origins: [origin] },
      }}
      onChange={vi.fn()}
    />,
  );
  return screen.getByRole<HTMLInputElement>('textbox', { name: 'Allowed HTTPS origins 1' });
}

it.each(['https://example.org', 'https://example.org:8443', 'https://[2001:db8::1]'])(
  'accepts the exact HTTPS origin %j',
  (origin) => {
    const field = renderOrigin(origin);
    expect(field).toHaveValue(origin);
    expect(field).toBeValid();
  },
);

it.each([
  '',
  'http://example.org',
  'https://example.org/files',
  'https://example.org/',
  'https://example.org?file=1',
  'https://example.org#file',
  'https://example.org:443',
  'https://Example.org',
  'https://*.example.org',
  'https://files..example.org',
  `https://${Array(4).fill('a'.repeat(63)).join('.')}`,
])('rejects an invalid attachment origin %j', (origin) => {
  const field = renderOrigin(origin);
  expect(field.validity.customError).toBe(true);
  expect(field).toHaveAccessibleDescription(
    'Enter an HTTPS origin without a path, such as https://example.org.',
  );
});
