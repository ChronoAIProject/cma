import { act, renderHook } from '@testing-library/react';
import { useMemo } from 'react';
import { expect, it } from 'vitest';
import { useFileDownloadNotice } from './useFileDownloadNotice';

it.each(['client', 'agentId', 'viewerId', 'authEpoch'] as const)(
  'isolates attempts and dismissals across a %s change and return',
  (changed) => {
    const original = { client: {}, agentId: 'agent-one', viewerId: 'reader-one', authEpoch: 1 };
    const replacement = { client: {}, agentId: 'agent-two', viewerId: 'reader-two', authEpoch: 2 };
    const view = renderHook(
      ({ client, agentId, viewerId, authEpoch }) => {
        const scope = useMemo(
          () => ({ client, agentId, viewerId, authEpoch }),
          [client, agentId, viewerId, authEpoch],
        );
        return useFileDownloadNotice(scope, false);
      },
      { initialProps: original },
    );
    const first = view.result.current;
    act(() => first.beginDownload()());
    const dismissal = view.result.current.notice;
    expect(dismissal).toBeDefined();
    let finishFirst = () => {};
    act(() => {
      finishFirst = first.beginDownload();
    });
    view.rerender({ ...original, [changed]: replacement[changed] });
    expect(view.result.current.notice).toBeUndefined();

    act(() => view.result.current.beginDownload()());
    expect(view.result.current.notice).toBeDefined();
    act(() => {
      first.beginDownload()();
      finishFirst();
      first.clear();
      dismissal?.dismiss();
    });
    expect(view.result.current.notice).toBeDefined();
    view.rerender(original);
    act(() => finishFirst());
    expect(view.result.current.notice).toBeUndefined();
  },
);

it('keeps only the newest interruption and discards it on dismissal or access loss', () => {
  const scope = {};
  const view = renderHook(({ denied }) => useFileDownloadNotice(scope, denied), {
    initialProps: { denied: false },
  });
  const { beginDownload } = view.result.current;
  act(() => beginDownload()());
  const previous = view.result.current.notice;
  let first = () => {};
  let second = () => {};
  act(() => {
    first = beginDownload();
    second = beginDownload();
  });
  expect(view.result.current.notice).toBeUndefined();
  act(first);
  expect(view.result.current.notice).toBeUndefined();
  act(second);
  act(() => previous?.dismiss());
  expect(view.result.current.notice).toBeDefined();
  act(() => view.result.current.notice?.dismiss());
  act(second);
  expect(view.result.current.notice).toBeUndefined();

  act(() => beginDownload()());
  expect(view.result.current.notice).toBeDefined();
  view.rerender({ denied: true });
  expect(view.result.current.notice).toBeUndefined();
  view.rerender({ denied: false });
  expect(view.result.current.notice).toBeUndefined();
});
