import { beforeEach, expect, it } from 'vitest';
import { botSetupHandoffKey, documentShareHandoffPrefix } from './persisted';
import {
  handoffGeneration,
  readVerifiedHandoff,
  resetVerifiedHandoffOwner,
  retainVerifiedHandoffOwner,
  stageVerifiedHandoff,
  suspendVerifiedHandoffOwner,
} from './verifiedHandoff';

const document = documentShareHandoffPrefix + 'doc_fixture';
const documentShare = 'a'.repeat(64);
const draft = JSON.stringify({ v: 1, name: 'Fixture Bot', instructions: 'Review the fixtures.' });
const handoffs = [
  [document, documentShare],
  [botSetupHandoffKey, draft],
] as const;

beforeEach(resetVerifiedHandoffOwner);

it('claims both handoffs for the first verified owner and fences the original writers', () => {
  const anonymous = handoffGeneration();
  for (const [key, payload] of handoffs) {
    stageVerifiedHandoff(key, payload, anonymous);
    expect(readVerifiedHandoff(key, 'first')).toBeUndefined();
  }
  retainVerifiedHandoffOwner('first');
  for (const [key, payload] of handoffs) expect(readVerifiedHandoff(key, 'first')).toBe(payload);

  retainVerifiedHandoffOwner('second');
  for (const [key, payload] of handoffs) {
    stageVerifiedHandoff(key, payload, anonymous);
    expect(readVerifiedHandoff(key, 'first')).toBeUndefined();
    expect(readVerifiedHandoff(key, 'second')).toBeUndefined();
    expect(sessionStorage.getItem(key)).toBeNull();
  }
});

it('keeps a setup URL with the last owner during a lapse and accepts a fresh document link', () => {
  retainVerifiedHandoffOwner('first');
  suspendVerifiedHandoffOwner();
  const anonymous = handoffGeneration();
  for (const [key, payload] of handoffs) stageVerifiedHandoff(key, payload, anonymous);

  retainVerifiedHandoffOwner('second');
  expect(readVerifiedHandoff(botSetupHandoffKey, 'second')).toBeUndefined();
  expect(readVerifiedHandoff(document, 'second')).toBe(documentShare);
});
