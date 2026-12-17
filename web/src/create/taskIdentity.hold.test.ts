import { afterEach, expect, it } from 'vitest';
import { holdTaskCreateRecord, releaseTaskCreateRecord, tabStorage } from '../state/persisted';
import { taskDraftStorageKey } from './taskDraftStorage';
import { retainTaskViewer } from './taskIdentity';

const owner = 'original-owner';
const draftKey = taskDraftStorageKey(owner);
const draft = 'Saved draft bytes';
const cleanupMarker = 'cma.auth.tab-cleanup';
const pendingCleanup = 'refresh-owner-change';

afterEach(() => {
  sessionStorage.clear();
  retainTaskViewer();
});

it('preserves the held draft when checking holds during a viewer change with cleanup pending', () => {
  retainTaskViewer(owner);
  sessionStorage.setItem(draftKey, draft);
  holdTaskCreateRecord(draftKey);
  const unrelatedRecord = 'cma:fixture-recovery';
  sessionStorage.setItem(unrelatedRecord, 'Recovery bytes');
  sessionStorage.setItem(cleanupMarker, pendingCleanup);

  retainTaskViewer('another-owner');

  expect(sessionStorage.getItem(draftKey)).toBe(draft);
  expect(sessionStorage.getItem(unrelatedRecord)).toBe('Recovery bytes');
  expect(sessionStorage.getItem(cleanupMarker)).toBe(pendingCleanup);
});

it('sets and releases a draft hold while leaving pending tab cleanup to tabStorage', () => {
  sessionStorage.setItem(draftKey, draft);
  sessionStorage.setItem(cleanupMarker, pendingCleanup);

  holdTaskCreateRecord(draftKey);

  expect(sessionStorage.getItem(draftKey)).toBe(draft);
  expect(sessionStorage.getItem(cleanupMarker)).toBe(pendingCleanup);
  expect(tabStorage().getItem(draftKey)).toBe(draft);

  sessionStorage.setItem(cleanupMarker, pendingCleanup);
  releaseTaskCreateRecord(draftKey);

  expect(sessionStorage.getItem(draftKey)).toBe(draft);
  expect(sessionStorage.getItem(cleanupMarker)).toBe(pendingCleanup);
  expect(tabStorage().getItem(draftKey)).toBeNull();
});
