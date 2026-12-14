import { fireEvent, screen } from '@testing-library/react';

export const listPath = '/api/event-gateway/v1/channel-connections';
export async function chooseConnection(method: 'Managed' | 'Relay') {
  if (method === 'Managed') fireEvent.click(screen.getByRole('radio', { name: 'Telegram' }));
  fireEvent.click(await screen.findByRole('radio', { name: method }));
}
export const ready = { connection_ref: 'ready-owned', status: 'ready', label: 'My Telegram bot' };
export function response(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status });
}
