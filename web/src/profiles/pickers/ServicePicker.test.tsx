import { flushQueryNotificationsInAct } from '../../data/testing/queryNotifications.test-support';
import { act, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import { ApiError, ProtocolError, TransportError } from '../../api-client/errors';
import { CmaClientProvider } from '../../api/context';
import { createProfileViewsClient } from '../../api/profiles';
import { transport } from '../../api-client/tests/resource-fixtures';
import { ScopePicker } from '../../agent/ScopePicker';
import { agentClient } from '../../test/agent';
import type { ServiceCatalogClient, ServiceCatalogEntry } from '../client';
import { ServicePicker } from './ServicePicker';

beforeEach(flushQueryNotificationsInAct);

const service = { id: 'api-github', name: 'GitHub' };
const sentinel = '<html>private-catalog-diagnostic</html>';
function picker(catalog: ServiceCatalogClient, onChange = vi.fn()) {
  return <ServicePicker catalog={catalog} value={[]} onChange={onChange} disabled={false} />;
}

it.each([
  [new ApiError(401, sentinel), /Sign in again/, false],
  [
    new ApiError(403, sentinel),
    /permission to use your own Sandboxes or manage your own profiles/,
    false,
  ],
  [new ApiError(503, sentinel, 'profile_services_unavailable'), /temporarily unavailable/, true],
  [new ProtocolError(sentinel), /invalid response/, true],
  [new TransportError(sentinel), /could not be reached/, true],
] as const)('explains %s without exposing upstream diagnostics', async (error, message, retry) => {
  const onChange = vi.fn();
  render(picker({ listServices: vi.fn().mockRejectedValue(error) }, onChange));
  expect(await screen.findByRole('alert')).toHaveTextContent(message);
  expect(document.body).not.toHaveTextContent('private-catalog-diagnostic');
  expect(screen.getByRole('textbox', { name: 'Search services' })).toBeDisabled();
  expect(screen.queryByText('No services available')).not.toBeInTheDocument();
  expect(Boolean(screen.queryByRole('button', { name: 'Try again' }))).toBe(retry);
  expect(onChange).not.toHaveBeenCalled();
});

it('recovers a failed catalog with an explicit read and never changes scope on retry', async () => {
  const catalog = {
    listServices: vi
      .fn()
      .mockRejectedValueOnce(new ApiError(503, sentinel))
      .mockResolvedValue([service]),
  };
  const onChange = vi.fn();
  render(picker(catalog, onChange));
  await screen.findByRole('alert');
  await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
  await screen.findByText('Search to find services.');
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
  const search = screen.getByRole('textbox', { name: 'Search services' });
  expect(search).toBeEnabled();
  expect(catalog.listServices).toHaveBeenCalledTimes(2);
  expect(onChange).not.toHaveBeenCalled();
  await userEvent.type(search, 'GitHub');
  await userEvent.click(screen.getByRole('checkbox', { name: 'GitHub' }));
  expect(onChange).toHaveBeenCalledWith(['api-github']);
});

it('shows an empty catalog even when required services remain visible', async () => {
  render(
    <ServicePicker
      catalog={{ listServices: vi.fn().mockResolvedValue([]) }}
      value={[]}
      disabled={false}
      onChange={vi.fn()}
      fixed={[{ id: 'ornn-api', reason: 'Required' }]}
    />,
  );
  expect(await screen.findByText('No services available')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: 'ornn-api Required' })).toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'ornn-api Required' })).toBeDisabled();
});

it('keeps fixed services in the selection while the optional picker hides them', async () => {
  const required = { id: 'fixture-required', name: 'Fixture required service' };
  const retained = 'fixture-retained';
  const onChange = vi.fn();
  render(
    <ServicePicker
      optionalTools
      catalog={{ listServices: vi.fn().mockResolvedValue([required, service]) }}
      value={[required.id, retained]}
      fixed={[
        { id: required.id, reason: 'Required' },
        { id: retained, reason: 'Already granted' },
      ]}
      disabled={false}
      onChange={onChange}
    />,
  );
  const github = await screen.findByRole('checkbox', { name: 'GitHub' });
  expect(screen.getAllByRole('checkbox')).toEqual([github]);
  await userEvent.click(github);
  expect(onChange).toHaveBeenCalledExactlyOnceWith([required.id, retained, service.id]);
});

it('searches the displayed tool label after redacting a catalogue name', async () => {
  const opaqueName = '0123456789abcdef0123456789abcdef';
  const user = userEvent.setup();
  render(
    <ServicePicker
      optionalTools
      catalog={{
        listServices: vi.fn().mockResolvedValue([{ id: 'fixture-tool', name: opaqueName }]),
      }}
      value={[]}
      disabled={false}
      onChange={vi.fn()}
    />,
  );

  const search = screen.getByRole('textbox', { name: 'Find a tool' });
  await screen.findByRole('checkbox', { name: 'Tool unavailable' });
  await user.type(search, opaqueName);
  expect(screen.getByRole('status')).toHaveTextContent('No services match your search.');
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();

  await user.clear(search);
  await user.type(search, 'Tool unavailable');
  expect(screen.getByRole('checkbox', { name: 'Tool unavailable' })).toBeVisible();
});

it('shows an empty catalog when it contains only model connections', async () => {
  render(
    picker({
      listServices: vi.fn().mockResolvedValue([
        { id: 'chrono-llm-public', name: 'Chrono LLM' },
        { id: 'cma:codex-subscription', name: 'Codex subscription' },
      ]),
    }),
  );
  expect(await screen.findByText('No services available')).toBeVisible();
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
  await userEvent.type(screen.getByRole('textbox', { name: 'Search services' }), 'Codex');
  expect(screen.getByRole('status')).toHaveTextContent('No services match your search.');
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
});

it('aborts old catalogs and hides their rows while the next owner catalog loads', async () => {
  let finish!: (entries: readonly ServiceCatalogEntry[]) => void;
  const first = { listServices: vi.fn().mockResolvedValue([service]) };
  const second: ServiceCatalogClient = {
    listServices: vi.fn(
      () =>
        new Promise<readonly ServiceCatalogEntry[]>((resolve) => {
          finish = resolve;
        }),
    ),
  };
  const { rerender } = render(picker(first));
  await screen.findByText('Search to find services.');
  const search = screen.getByRole('textbox', { name: 'Search services' });
  await userEvent.type(search, 'GitHub');
  expect(screen.getByRole('checkbox', { name: 'GitHub' })).toBeVisible();
  rerender(picker(second));
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  expect(search).toBeDisabled();
  expect(search).toHaveValue('');
  await act(async () => finish([{ id: 'second-owner', name: 'Second owner service' }]));
  await userEvent.type(search, 'Second owner');
  expect(screen.getByRole('checkbox', { name: 'Second owner service' })).toBeVisible();
});

it('ignores a late catalog response after its owner changes or the picker unmounts', async () => {
  let finish!: (entries: readonly ServiceCatalogEntry[]) => void;
  const first = {
    listServices: vi.fn<ServiceCatalogClient['listServices']>(
      () =>
        new Promise<readonly ServiceCatalogEntry[]>((resolve) => {
          finish = resolve;
        }),
    ),
  };
  const second = { listServices: vi.fn().mockResolvedValue([]) };
  const { rerender, unmount } = render(picker(first));
  rerender(picker(second));
  expect(first.listServices.mock.calls[0]?.[0]?.signal?.aborted).toBe(true);
  await screen.findByText('No services available');
  await act(async () => finish([service]));
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  unmount();
});

for (const { name, optionalTools, message } of [
  {
    name: 'honors Retry-After without automatically reading or changing scope',
    optionalTools: false,
    message: 'Too many catalog requests',
  },
  {
    name: 'honors Retry-After without reading or changing optional tool scope',
    optionalTools: true,
    message: 'Available tools could not be loaded.',
  },
]) {
  it(name, async () => {
    vi.useFakeTimers();
    try {
      const catalog = {
        listServices: vi
          .fn()
          .mockRejectedValue(new ApiError(429, sentinel, 'rate_limited', 'request-example', 3000)),
      };
      const onChange = vi.fn();
      const { rerender } = render(
        <ServicePicker
          catalog={catalog}
          value={[]}
          onChange={onChange}
          disabled={false}
          optionalTools={optionalTools}
        />,
      );
      await act(async () => {});
      const retry = screen.getByRole('button', { name: 'Try again' });
      expect(retry).toBeDisabled();
      const alert = screen.getByRole('alert');
      expect(alert).toHaveTextContent(message);
      if (optionalTools) {
        expect(alert).not.toHaveTextContent('request-example');
        expect(alert).not.toHaveTextContent('rate_limited');
      }
      await act(async () => vi.advanceTimersByTimeAsync(1500));
      rerender(
        <ServicePicker
          catalog={catalog}
          value={[]}
          onChange={onChange}
          disabled={false}
          optionalTools={optionalTools}
          help="Choose tools for this task."
        />,
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1499);
      });
      expect(retry).toBeDisabled();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(retry).toBeEnabled();
      expect(catalog.listServices).toHaveBeenCalledOnce();
      expect(onChange).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
}

it('shows optional matches after search and retains selected, required and requested services', async () => {
  const user = userEvent.setup();
  const catalog = {
    listServices: vi.fn().mockResolvedValue([service, { id: 'storage', name: 'Storage' }]),
  };
  const onChange = vi.fn();
  render(
    <ServicePicker
      catalog={catalog}
      value={['storage', 'retained-service']}
      fixed={[
        { id: 'ornn-api', reason: 'Required' },
        { id: 'requested-service', reason: 'Requested' },
      ]}
      disabled={false}
      onChange={onChange}
    />,
  );
  await screen.findByText('Search to find services.');
  const search = screen.getByRole('textbox', { name: 'Search services' });
  const status = screen.getByRole('status');
  expect(search).toHaveAccessibleDescription(/^Search to find services\./);
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  await user.type(search, '   ');
  expect(status).toHaveTextContent('Search to find services.');
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  await user.type(search, 'missing');
  expect(status).toHaveTextContent('No services match your search.');
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  expect(screen.getByRole('checkbox', { name: 'Storage' })).toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'ornn-api Required' })).toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'requested-service Requested' })).toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'requested-service Requested' })).toBeDisabled();
  expect(screen.getByRole('checkbox', { name: 'Service unavailable' })).toBeChecked();
  expect(search).toHaveFocus();
  await user.clear(search);
  expect(screen.getByRole('status')).toBe(status);
  expect(status).toHaveTextContent('Search to find services.');
  expect(screen.queryByRole('checkbox', { name: 'GitHub' })).not.toBeInTheDocument();
  await user.type(search, ' GiThUb ');
  expect(status).toHaveTextContent('1 service matches your search');
  expect(screen.getByRole('checkbox', { name: 'GitHub' })).toBeVisible();
  expect(search).toHaveFocus();
  expect(onChange).not.toHaveBeenCalled();
});

for (const { name, optionalTools, searchLabel } of [
  {
    name: 'returns focus to search when an unmatched service is unchecked and disappears',
    optionalTools: false,
    searchLabel: 'Search services',
  },
  {
    name: 'returns focus to Find a tool when an unmatched tool is unchecked and disappears',
    optionalTools: true,
    searchLabel: 'Find a tool',
  },
]) {
  it(name, async () => {
    const catalog = { listServices: vi.fn().mockResolvedValue([service]) };
    function Selection() {
      const [value, setValue] = useState<readonly string[]>([service.id]);
      return (
        <ServicePicker
          catalog={catalog}
          value={value}
          onChange={setValue}
          disabled={false}
          optionalTools={optionalTools}
        />
      );
    }
    const user = userEvent.setup();
    render(<Selection />);
    const selected = await screen.findByRole('checkbox', { name: 'GitHub' });
    const search = screen.getByRole('textbox', { name: searchLabel });
    await user.type(search, 'missing');
    await user.tab();
    expect(selected).toHaveFocus();
    await user.keyboard(' ');
    expect(selected).not.toBeInTheDocument();
    expect(search).toHaveFocus();
  });
}

it('stages an eligible unconnected service and resolves fixed labels from the same catalog', async () => {
  const sdk = transport();
  sdk.answer({
    view: 'requestable',
    complete: true,
    items: [
      {
        id: 'lean4human',
        catalog_id: 'catalog-review',
        name: 'Lean4Human',
        auth_method: 'none',
        connected: false,
      },
      { id: 'ornn-api', catalog_id: 'catalog-skill', name: 'Skill Library' },
      { id: 'storage', catalog_id: 'catalog-storage', name: 'File Storage' },
      { id: 'notes', catalog_id: 'catalog-notes', name: 'Project Notes' },
    ],
  });
  const onChange = vi.fn();
  render(
    <CmaClientProvider client={agentClient()} profiles={createProfileViewsClient(sdk.client)}>
      <ScopePicker
        value={['storage', 'notes']}
        fixed={['storage']}
        requested={['notes', 'unlisted-example']}
        disabled={false}
        onChange={onChange}
      />
    </CmaClientProvider>,
  );
  await screen.findByText('Skill Library', { exact: true });
  const fixed = screen.getByRole('list', { name: 'Services' });
  expect(fixed).toHaveTextContent('Skill LibraryRequired');
  expect(fixed).toHaveTextContent('File StorageAlready granted');
  expect(fixed).toHaveTextContent('Project NotesRequested');
  expect(fixed).toHaveTextContent('Service not listedRequested');
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
  expect(screen.queryByText('unlisted-example')).not.toBeInTheDocument();

  const user = userEvent.setup();
  const search = screen.getByRole('searchbox', { name: 'Search services' });
  await user.type(search, 'nonmatching');
  expect(screen.getByRole('status')).toHaveTextContent('No services match your search.');
  expect(onChange).not.toHaveBeenCalled();
  await user.clear(search);
  await user.type(search, 'lean4human');
  expect(screen.getByRole('status')).toHaveTextContent('1 service matches your search.');
  expect(screen.getByText('Connection required')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Select Lean4Human' }));
  expect(onChange).toHaveBeenCalledWith([
    'chrono-llm-public',
    'ornn-api',
    'storage',
    'notes',
    'unlisted-example',
    'lean4human',
  ]);
  expect(sdk.calls.map(({ init, url }) => [init.method, new URL(url).search])).toEqual([
    ['GET', '?view=requestable'],
  ]);
});

it('keeps failed requestable reads distinct from an unlisted service or a search miss', async () => {
  const sdk = transport();
  sdk.answer(
    { status: 503, code: 'profile_services_unavailable', detail: 'Catalog unavailable' },
    503,
  );
  const onChange = vi.fn();
  render(
    <CmaClientProvider client={agentClient()} profiles={createProfileViewsClient(sdk.client)}>
      <ScopePicker
        value={[]}
        requested={['unlisted-example']}
        disabled={false}
        onChange={onChange}
      />
    </CmaClientProvider>,
  );
  expect(await screen.findByRole('alert')).toHaveTextContent(/temporarily unavailable/);
  expect(screen.getByRole('list', { name: 'Services' })).toHaveTextContent(
    'Service unavailableRequested',
  );
  expect(screen.queryByText('Service not listed')).not.toBeInTheDocument();
  expect(screen.getByRole('status')).not.toHaveTextContent('No services match your search.');
  expect(onChange).not.toHaveBeenCalled();
  expect(sdk.calls.map(({ url }) => new URL(url).search)).toEqual(['?view=requestable']);
});

it('keeps an active optional grant removable when the catalog no longer lists it', async () => {
  const sdk = transport();
  sdk.answer({ view: 'requestable', complete: true, items: [] });
  const onChange = vi.fn();
  render(
    <CmaClientProvider client={agentClient()} profiles={createProfileViewsClient(sdk.client)}>
      <ScopePicker
        value={['unlisted-active']}
        granted={['unlisted-active']}
        disabled={false}
        onChange={onChange}
      />
    </CmaClientProvider>,
  );

  await userEvent.click(await screen.findByRole('button', { name: 'Remove Service unavailable' }));
  expect(onChange).toHaveBeenCalledWith(['chrono-llm-public', 'ornn-api']);
  expect(screen.queryByText('unlisted-active')).not.toBeInTheDocument();
});
