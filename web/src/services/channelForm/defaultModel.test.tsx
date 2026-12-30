import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../../api/context';
import { unavailableClient } from '../../api/client';
import type { CreationClient, CreationProfile, ProfileChoice } from '../../create/client';
import { ChannelStudio } from '../studio/ChannelStudio';
import {
  channelInput,
  enterStudioAgent,
  nextStudioStep,
  enterChannelField as edit,
} from './fields.test-support';
import { readDefaultModel } from './defaultModel';
import { readNewChannelDraft, writeNewChannelDraft } from './newChannelDraft';
import { newChannelDraft } from './model';
import { fixtureProfile } from './model.fixtures';

const auth = vi.hoisted(() => ({ viewer: 'owner', signal: new AbortController().signal }));
vi.mock('../../auth/identity', () => ({
  useAuthenticatedSubject: () => auth.viewer,
  useSessionReadSignal: () => auth.signal,
  useIdentityUncertain: () => false,
}));
const choice = {
  id: 'agp_fixture',
  revision: 2,
  name: 'Default',
  source: 'default',
} satisfies ProfileChoice;
const model = 'gpt-7-fixture';
function deferProfile() {
  let resolve: (value: CreationProfile) => void = () => {
    throw new Error('Missing resolver');
  };
  const promise = new Promise<CreationProfile>((finish) => {
    resolve = finish;
  });
  return { promise, resolve };
}
function profile(value?: string, ref = choice): CreationProfile {
  return {
    kind: 'agent',
    name: 'Default',
    requiresConfirmation: false,
    disclosures: [],
    revision: {
      profileId: ref.id,
      revision: ref.revision,
      digest: 'fixture-digest',
      publishedAt: '',
      content: {
        model: value,
        thinkingEffort: 'high',
        permissionLevel: 'autonomous',
        skills: [],
        systemPrompt: '',
      },
    },
  };
}
function client(value = profile(model)) {
  return {
    listProfiles: vi.fn<CreationClient['listProfiles']>().mockResolvedValue({ items: [choice] }),
    readProfile: vi.fn<CreationClient['readProfile']>().mockResolvedValue(value),
  };
}
function view(creation: CreationClient, owner = 'owner', restored = readNewChannelDraft(owner)) {
  return (
    <CmaClientProvider client={unavailableClient} creation={creation}>
      <ChannelStudio
        ownerSubject={owner}
        initialDraft={restored}
        recoverDraft
        onDone={vi.fn()}
        denied={vi.fn()}
      />
    </CmaClientProvider>
  );
}
const field = () => channelInput('Model');
function submit() {
  const form = screen.getByRole('button', { name: 'Create channel' }).closest('form');
  if (!form) throw new Error('Missing create form');
  fireEvent.submit(form);
}
function complete() {
  edit('Provider agent key', 'fixture-provider');
  nextStudioStep();
}
afterEach(() => {
  sessionStorage.clear();
  vi.unstubAllGlobals();
  auth.viewer = 'owner';
  auth.signal = new AbortController().signal;
});

it('reads one immutable revision and preserves its reference when the pointer moves', async () => {
  const creation = client();
  const next = { ...choice, id: 'agp_next', revision: 3 };
  const signal = new AbortController().signal;
  await expect(readDefaultModel(creation, signal)).resolves.toMatchObject({
    model,
    reference: { id: choice.id, revision: 2, digest: 'fixture-digest' },
  });
  creation.listProfiles.mockResolvedValueOnce({ items: [next] });
  creation.readProfile.mockResolvedValueOnce(profile('gpt-8-fixture', next));
  await expect(readDefaultModel(creation, signal)).resolves.toMatchObject({
    model: 'gpt-8-fixture',
    reference: { id: next.id, revision: 3 },
  });
  expect(creation.readProfile).toHaveBeenLastCalledWith('agent', next, { signal });
});
it.each([
  profile(model, { ...choice, id: 'agp_wrong' }),
  profile(model, { ...choice, revision: 99 }),
  { ...profile(model), kind: 'sandbox' },
  profile(''),
  profile('  '),
  profile('ü'.repeat(257)),
])('rejects a mismatched or malformed default revision', async (value) => {
  const creation = client();
  // The injected transport can violate its declaration.
  Object.assign(creation, { readProfile: async () => value });
  await expect(readDefaultModel(creation, new AbortController().signal)).rejects.toThrow();
});

it('rejects null while representing an absent model on an otherwise valid revision', async () => {
  const creation = client(profile());
  await expect(readDefaultModel(creation, new AbortController().signal)).resolves.toMatchObject({
    model: undefined,
  });
  const value = profile();
  Object.assign(value.revision.content, { model: null });
  creation.readProfile.mockResolvedValueOnce(value);
  await expect(readDefaultModel(creation, new AbortController().signal)).rejects.toThrow(/model/);
});

it('submits the observed non-historical default and reuses the exact pending body and key', async () => {
  const creation = client();
  const fetcher = vi.fn().mockRejectedValue(new Error('Unconfirmed'));
  vi.stubGlobal('fetch', fetcher);
  const rendered = await act(async () => render(view(creation)));
  enterStudioAgent();
  expect(field()).toHaveValue(model);
  complete();
  await act(async () => submit());
  expect(screen.getByText('Unconfirmed')).toBeVisible();
  expect(JSON.parse(fetcher.mock.calls[0]?.[1].body).profile.model.model).toBe(model);
  const replacement = client(profile('gpt-8-fixture'));
  rendered.rerender(view(replacement, 'owner', undefined));
  const retry = screen.getByRole('button', { name: 'Retry same request' });
  await act(async () => fireEvent.click(retry));
  expect(fetcher).toHaveBeenCalledTimes(2);
  expect(fetcher.mock.calls[1]?.[0]).toBe(fetcher.mock.calls[0]?.[0]);
  for (const field of ['method', 'body', 'headers'])
    expect(fetcher.mock.calls[1]?.[1][field]).toEqual(fetcher.mock.calls[0]?.[1][field]);
  expect(replacement.listProfiles).not.toHaveBeenCalled();
});

it('keeps user edits when the default arrives late', async () => {
  const deferred = deferProfile();
  const creation = client();
  creation.readProfile.mockReturnValueOnce(deferred.promise);
  render(view(creation));
  await waitFor(() => expect(creation.readProfile).toHaveBeenCalledOnce());
  enterStudioAgent('Edited');
  edit('Model', 'gpt-manual');
  await act(() => deferred.resolve(profile(model)));
  expect(field()).toHaveValue('gpt-manual');
  fireEvent.click(screen.getByRole('button', { name: 'Back' }));
  expect(screen.getByLabelText('Channel name')).toHaveValue('Edited');
});

it('ignores reads from earlier viewers and an earlier authorization for the same viewer', async () => {
  const reads = Array.from({ length: 4 }, () => deferProfile());
  const creation = client();
  for (const read of reads) creation.readProfile.mockReturnValueOnce(read.promise);
  const rendered = render(view(creation));
  await waitFor(() => expect(creation.readProfile).toHaveBeenCalledTimes(1));
  for (const [index, viewer] of ['other-owner', 'owner', 'owner'].entries()) {
    auth.viewer = viewer;
    auth.signal = new AbortController().signal;
    rendered.rerender(view(creation));
    await waitFor(() => expect(creation.readProfile).toHaveBeenCalledTimes(index + 2));
  }
  enterStudioAgent();
  await act(() => reads.slice(0, 3).forEach((read) => read.resolve(profile('gpt-stale'))));
  expect(field()).toHaveValue('');
  await act(() => reads[3]?.resolve(profile(model)));
  expect(field()).toHaveValue(model);
});

it('distinguishes failed reads, missing models and retry, without allowing a model-less send', async () => {
  const creation = client(profile());
  creation.listProfiles.mockRejectedValueOnce(new Error('403'));
  creation.listProfiles.mockRejectedValueOnce(new TypeError('Network unavailable'));
  const fetcher = vi.fn().mockRejectedValue(new Error('Unconfirmed'));
  vi.stubGlobal('fetch', fetcher);
  const denied = vi.fn();
  render(
    <CmaClientProvider client={unavailableClient} creation={creation}>
      <ChannelStudio ownerSubject="owner" onDone={vi.fn()} denied={denied} />
    </CmaClientProvider>,
  );
  enterStudioAgent();
  await screen.findByText('Choose a model to continue.');
  const retry = screen.getByRole('button', { name: 'Retry default model' });
  fireEvent.click(retry);
  await waitFor(() => expect(creation.listProfiles).toHaveBeenCalledTimes(2));
  fireEvent.click(await screen.findByRole('button', { name: 'Retry default model' }));
  await screen.findByText('Choose a model to continue.');
  complete();
  expect(screen.getByRole('heading', { name: 'Choose an Agent and replies' })).toBeVisible();
  expect(fetcher).not.toHaveBeenCalled();
  expect(denied).not.toHaveBeenCalled();
  edit('Model', 'gpt-manual');
  nextStudioStep();
  submit();
  await waitFor(() => expect(fetcher).toHaveBeenCalledOnce());
});

it.each(['gpt-saved', undefined])(
  'restores a saved draft with model %s without reseeding',
  (saved) => {
    const draft = newChannelDraft('owner');
    writeNewChannelDraft(
      'owner',
      {
        ...draft,
        name: 'Saved channel',
        profile: saved ? fixtureProfile('owner', saved) : draft.profile,
      },
      false,
    );
    const creation = client();
    const rendered = render(view(creation));
    expect(screen.getByLabelText('Channel name')).toHaveValue('Saved channel');
    enterStudioAgent('Saved channel');
    expect(field()).toHaveValue(saved ?? '');
    rendered.rerender(view(client(profile('gpt-new-default'))));
    expect(field()).toHaveValue(saved ?? '');
    expect(creation.listProfiles).not.toHaveBeenCalled();
  },
);
