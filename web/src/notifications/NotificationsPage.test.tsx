import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createClient, type InboxNotification } from '@cma/client';
import { createRestWebClient } from '../api/rest';
import { consoleLinks } from '../ConsoleLinks';
import { Operations } from '../operator/Operations';
import { operatorClient } from '../operator/testFixtures';
import { parseRoute, routePath } from '../routing/routes';
import { routeLoadingLabel, routeTitle } from '../routing/routePresentation';
import { renderWithQueryClient } from '../test/query';
import type { NotificationsClient } from '../data/notifications/queries';
import { deferred } from '../data/testing/deferred.test-support';
import { NotificationComposer } from './NotificationComposer';
import { NotificationsPage } from './NotificationsPage';

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  window.history.replaceState(null, '', '/');
});

const notice: InboxNotification = {
  id: 'notice-1',
  text: '<img src=x> Studio is paused.',
  read: false,
  link: { kind: 'sandbox', id: 'sandbox-1' },
};

function client(overrides: Partial<NotificationsClient> = {}): NotificationsClient {
  return {
    list: vi
      .fn()
      .mockResolvedValue({ items: [notice], unread_count: 1, watermark: '9', next: null }),
    open: vi.fn().mockResolvedValue(notice),
    markRead: vi.fn().mockResolvedValue(undefined),
    markAllRead: vi.fn().mockResolvedValue(undefined),
    present: vi.fn().mockResolvedValue(undefined),
    preview: vi.fn().mockResolvedValue({ id: 'preview-1', recipients: 4, expires_at: 2000 }),
    send: vi.fn().mockResolvedValue({ id: 'notice-1' }),
    withdraw: vi.fn().mockResolvedValue({ id: 'notice-1' }),
    ...overrides,
  };
}

it('keeps the notification client and sidebar off by default', () => {
  const sdk = createClient({ baseUrl: 'https://fixture.invalid' });
  vi.stubEnv('VITE_NOTIFICATIONS_ENABLED', '');
  expect(createRestWebClient(sdk).notifications).toBeUndefined();
  expect(consoleLinks({ kind: 'agent_manager' }, {}).some(({ id }) => id === 'notifications')).toBe(
    false,
  );
  vi.stubEnv('VITE_NOTIFICATIONS_ENABLED', 'true');
  expect(createRestWebClient(sdk).notifications).toBe(sdk.notifications);
});

it('passes the opaque next cursor to the server and offers a way back from an empty page', async () => {
  const list = vi
    .fn<NotificationsClient['list']>()
    .mockImplementation(async (cursor) =>
      cursor === 'next+/?='
        ? { items: [], unread_count: 1, watermark: '9', next: null }
        : { items: [notice], unread_count: 1, watermark: '9', next: 'next+/?=' },
    );
  renderWithQueryClient(<NotificationsPage api={client({ list })} active />);
  fireEvent.click(await screen.findByRole('button', { name: 'Next page' }));
  expect(await screen.findByText('No notifications')).toBeVisible();
  expect(list).toHaveBeenLastCalledWith('next+/?=', expect.any(Object));
  fireEvent.click(screen.getByRole('button', { name: 'Previous page' }));
  expect(await screen.findByRole('link', { name: notice.text })).toBeVisible();
});

it('round-trips the inbox and selected item through the console routes', () => {
  for (const route of [
    { kind: 'notifications' },
    { kind: 'notifications', notificationId: 'notice~a:3' },
  ] as const) {
    expect(parseRoute(routePath(route))).toEqual(route);
  }
});

it('localizes the bell, inbox, detail and operator page in Chinese', async () => {
  vi.spyOn(navigator, 'language', 'get').mockReturnValue('zh-CN');
  const api = client();
  const route = { kind: 'notifications', notificationId: notice.id } as const;
  expect(routeTitle(route)).toBe('通知详情');
  expect(routeLoadingLabel(route)).toBe('正在加载通知');
  expect(consoleLinks(route, { notifications: true, unreadNotifications: 2 })[0]).toMatchObject({
    label: '通知',
    accessibleLabel: '通知，2 条未读',
    badge: 2,
  });
  const page = renderWithQueryClient(<NotificationsPage api={api} active />);
  expect(await screen.findByText('1 条未读')).toBeVisible();
  expect(screen.getByRole('button', { name: '全部标为已读' })).toBeVisible();
  page.rerender(<NotificationsPage api={api} active notificationId={notice.id} />);
  expect(await screen.findByRole('link', { name: '打开沙箱' })).toBeVisible();
  page.unmount();

  window.history.replaceState(null, '', '/operations?tab=settings&section=notifications');
  renderWithQueryClient(
    <Operations
      client={operatorClient()}
      notifications={api}
      capabilities={['configure_platform']}
    />,
  );
  expect(screen.getByRole('link', { name: '通知', current: 'page' })).toBeVisible();
  expect(await screen.findByRole('heading', { name: '发送通知' })).toBeVisible();
  expect(screen.getByRole('textbox', { name: '通知内容' })).toBeVisible();
  expect(screen.getByText('需要活动日志和用户目录的访问权限才能选择收件人。')).toBeVisible();
});

it('keeps the composer unavailable with the feature off or without operator authority', () => {
  window.history.replaceState(null, '', '/operations?tab=settings&section=notifications');
  const operator = operatorClient();
  const off = renderWithQueryClient(
    <Operations client={operator} capabilities={['configure_platform']} />,
  );
  expect(screen.getByText('Notification sending unavailable')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Notifications' })).not.toBeInTheDocument();
  off.unmount();

  renderWithQueryClient(
    <Operations client={operator} notifications={client()} capabilities={['read_activity_log']} />,
  );
  expect(screen.queryByRole('heading', { name: 'Send a notification' })).not.toBeInTheDocument();
});

it('shows the plain-text inbox and marks all through the actual watermark', async () => {
  const api = client();
  const view = renderWithQueryClient(<NotificationsPage api={api} active />);
  expect(await screen.findByRole('link', { name: notice.text })).toHaveAttribute(
    'href',
    '/notifications/notice-1',
  );
  expect(view.container.querySelector('img')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Mark all as read' }));
  await waitFor(() => expect(api.markAllRead).toHaveBeenCalledWith('9', expect.any(Object)));
});

it('opens the typed destination and marks only the selected notification read', async () => {
  const api = client();
  renderWithQueryClient(<NotificationsPage api={api} notificationId={notice.id} active />);
  expect(await screen.findByRole('link', { name: 'Open Sandbox' })).toHaveAttribute(
    'href',
    '/sandboxes/sandbox-1',
  );
  expect(api.markRead).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Mark as read' }));
  await waitFor(() => expect(api.markRead).toHaveBeenCalledWith(notice.id, expect.any(Object)));
});

it('acknowledges an intersecting detail on shared page focus and retries a failed request', async () => {
  let notify!: IntersectionObserverCallback;
  const disconnect = vi.fn();
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback: IntersectionObserverCallback) {
        notify = callback;
      }
      observe = vi.fn();
      disconnect = disconnect;
    },
  );
  const intersection = (isIntersecting: boolean) =>
    notify([{ isIntersecting } as IntersectionObserverEntry], {} as IntersectionObserver);
  const visibilityChanged = () =>
    fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  const visibility = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
  const hasFocus = vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  const first = deferred<void>();
  const retry = deferred<void>();
  const present = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(retry.promise);
  const view = renderWithQueryClient(
    <NotificationsPage api={client({ present })} notificationId={notice.id} active />,
  );
  await screen.findByRole('link', { name: 'Open Sandbox' });

  await act(async () => intersection(true));
  expect(present).not.toHaveBeenCalled();

  visibility.mockReturnValue('visible');
  hasFocus.mockReturnValue(false);
  await act(async () => visibilityChanged());
  expect(present).not.toHaveBeenCalled();

  await act(async () => intersection(false));
  hasFocus.mockReturnValue(true);
  await act(async () => fireEvent.focus(window));
  expect(present).not.toHaveBeenCalled();

  hasFocus.mockReturnValue(false);
  await act(async () => intersection(true));
  expect(present).not.toHaveBeenCalled();
  hasFocus.mockReturnValue(true);
  await act(async () => fireEvent.focus(window));
  expect(present).toHaveBeenCalledExactlyOnceWith(notice.id, expect.any(Object));

  await act(async () => visibilityChanged());
  expect(present).toHaveBeenCalledTimes(1);
  await act(async () => first.reject(new Error('lost response')));
  expect(present).toHaveBeenCalledTimes(1);
  await act(async () => visibilityChanged());
  expect(present).toHaveBeenCalledTimes(2);
  expect(present).toHaveBeenLastCalledWith(notice.id, expect.any(Object));

  await act(async () => retry.resolve(undefined));
  await act(async () => visibilityChanged());
  expect(present).toHaveBeenCalledTimes(2);
  view.unmount();
  expect(disconnect).toHaveBeenCalledOnce();
});

it('confirms the preview count and retains one request key on an uncertain send', async () => {
  const send = vi
    .fn()
    .mockRejectedValueOnce(new Error('lost response'))
    .mockResolvedValue({ id: 'notice-1' });
  renderWithQueryClient(<NotificationComposer api={client({ send })} />);
  fireEvent.click(screen.getByRole('button', { name: /^audience/i }));
  fireEvent.click(await screen.findByRole('option', { name: 'All registered people' }));
  fireEvent.change(screen.getByRole('textbox', { name: 'Message' }), {
    target: { value: 'Test notification' },
  });
  fireEvent.click(screen.getByRole('button', { name: 'Preview audience' }));
  const dialog = await screen.findByRole('dialog', { name: 'Confirm notification' });
  expect(within(dialog).getByText('4 recipients')).toBeVisible();
  fireEvent.click(within(dialog).getByRole('button', { name: 'Send notification' }));
  fireEvent.click(await within(dialog).findByRole('button', { name: 'Retry send' }));
  await screen.findByText('Notification sent.');
  expect(send.mock.calls).toHaveLength(2);
  expect(send.mock.calls[0]?.[0]).toEqual(send.mock.calls[1]?.[0]);
  expect(send.mock.calls[0]?.[1].idempotencyKey).toBe(send.mock.calls[1]?.[1].idempotencyKey);
});
