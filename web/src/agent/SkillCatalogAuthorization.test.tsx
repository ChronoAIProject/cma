import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  navigateToServiceAuthorization,
  startServiceAuthorization,
} from '../auth/serviceAuthorization';
import { SkillCatalogAuthorization } from './SkillCatalogAuthorization';

vi.mock('../auth/serviceAuthorization', () => ({
  startServiceAuthorization: vi.fn(),
  navigateToServiceAuthorization: vi.fn(),
}));
const start = vi.mocked(startServiceAuthorization);
const navigate = vi.mocked(navigateToServiceAuthorization);
const authorize = () => screen.getByRole('button', { name: 'Authorize Ornn access' });

afterEach(() => vi.resetAllMocks());

it('starts one request and keeps the successful redirect from submitting again', async () => {
  start.mockResolvedValue('https://example.test/authorize');
  render(<SkillCatalogAuthorization agentId="agent-a" owner="viewer-a" />);
  const button = authorize();
  fireEvent.click(button);
  fireEvent.click(button);
  await waitFor(() => expect(navigate).toHaveBeenCalledOnce());
  expect(start).toHaveBeenCalledWith(
    { type: 'agent', id: 'agent-a' },
    'viewer-a',
    '/agents/agent-a',
    expect.any(AbortSignal),
    'skill_catalog',
  );
  fireEvent.click(button);
  expect(start).toHaveBeenCalledOnce();
});

it('lets the user retry a rejected request and aborts it if the Agent changes', async () => {
  let signal: AbortSignal | undefined;
  let finish!: (destination: string) => void;
  start
    .mockRejectedValueOnce(new Error('Unavailable'))
    .mockImplementationOnce((_, __, ___, request) => {
      signal = request;
      return new Promise((resolve) => {
        finish = resolve;
      });
    });
  const view = render(<SkillCatalogAuthorization agentId="agent-a" owner="viewer-a" />);
  fireEvent.click(authorize());
  expect(await screen.findByRole('link', { name: 'sign in again' })).toBeVisible();
  fireEvent.click(authorize());
  await waitFor(() => expect(signal).toBeDefined());
  view.rerender(<SkillCatalogAuthorization agentId="agent-b" owner="viewer-a" />);
  expect(signal?.aborted).toBe(true);
  await act(async () => finish('https://example.test/authorize'));
  expect(navigate).not.toHaveBeenCalled();
  expect(authorize()).toBeEnabled();
});
