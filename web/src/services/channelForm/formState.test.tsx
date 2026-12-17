import { act, render, renderHook, screen, within } from '@testing-library/react';
import { expect, it } from 'vitest';
import { useStudioForm } from '../studio/session';
import { studioIssue } from '../studio/fieldRegistry';
import { newChannelDraft } from './model';
import { ValidationMessageScope, useServerFieldError } from '../studio/FieldIssues';

function Message({ path, descendants = false }: { path: string; descendants?: boolean }) {
  return <div>{useServerFieldError(path, descendants) ?? 'No error'}</div>;
}

it('projects group and indexed validation issues independently and clears them on correction', () => {
  const { result } = renderHook(() => useStudioForm(undefined, 'fixture-owner'));
  act(() => {
    result.current.edit('routing', { rules: [{ id: 'one', targets: ['default'] }, { id: 'two' }] });
    result.current.edit('draft', {
      ...result.current.draft,
      sources: [{ type: 'telegram', bot_id: '42' }],
    });
    result.current.edit('credentials', { hmac_secrets: [{ key_id: 'fixture' }] });
    result.current.reportStudioIssues(
      [
        '/routing/rules: Too many rules.',
        '/routing/rules/1/id: Choose a unique ID.',
        '/credentials/hmac_secrets/0/secret: Enter a secret.',
        '/sources/0/route_ids: Choose unique routes.',
      ].map((message) => studioIssue(message, result.current.entities())),
    );
  });
  const view = () => (
    <ValidationMessageScope value={result.current.errors}>
      <section aria-label="Routing group">
        <Message path="/routing/rules" />
      </section>
      <section aria-label="First rule">
        <Message path="/routing/rules/0/id" />
      </section>
      <section aria-label="Second rule">
        <Message path="/routing/rules/1/id" />
      </section>
      <section aria-label="HMAC">
        <Message path="/credentials/hmac_secrets/0/secret" />
      </section>
      <section aria-label="Producer">
        <Message path="/sources/0/route_ids" />
      </section>
    </ValidationMessageScope>
  );
  const { rerender } = render(view());
  const message = (label: string) => within(screen.getByRole('region', { name: label }));
  expect(message('Routing group').getByText('Too many rules.')).toBeVisible();
  expect(message('First rule').getByText('No error')).toBeVisible();
  expect(message('Second rule').getByText('Choose a unique ID.')).toBeVisible();
  expect(message('HMAC').getByText('Enter a secret.')).toBeVisible();
  expect(message('Producer').getByText('Choose unique routes.')).toBeVisible();
  expect(result.current.isDirty).toBe(true);
  act(() => result.current.reportStudioIssues([]));
  rerender(view());
  expect(screen.getAllByText('No error')).toHaveLength(5);
});

it('restores a dirty draft against the original defaults without restoring credentials', () => {
  const fields = { ...newChannelDraft('fixture-owner'), name: 'Restored channel' };
  const { result } = renderHook(() =>
    useStudioForm(undefined, 'fixture-owner', { fields, open: true, privateFields: true }),
  );
  expect(result.current.draft.name).toBe('Restored channel');
  expect(result.current.credentials).toEqual({});
  expect(result.current.isDirty).toBe(true);
});
