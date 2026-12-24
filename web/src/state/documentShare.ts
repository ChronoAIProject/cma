import { clearShareToken, refresh } from '../routing/history';
import { documentShareHandoffPrefix } from './persisted';
import { heldShareToken, releaseShareToken } from './shareLink';
import {
  handoffGeneration,
  isVerifiedHandoffOwner,
  readVerifiedHandoff,
  stageVerifiedHandoff,
  validShareToken as validDocumentShareToken,
} from './verifiedHandoff';

export { validDocumentShareToken };

/** Put fresh link authority in tab storage before leaving for sign-in. */
export function retainDocumentShareForSignIn(id: string, generation = handoffGeneration()) {
  if (generation !== handoffGeneration()) return;
  refresh();
  const key = documentShareHandoffPrefix + id;
  const token = heldShareToken(key);
  if (!token) return;
  try {
    stageVerifiedHandoff(key, token, generation);
    if (!clearShareToken()) throw new Error('The browser kept the share token in the address.');
  } catch {
    throw new Error('Allow session storage, then reopen the document link to sign in.');
  }
  releaseShareToken(key);
}

export function claimDocumentShareToken(id: string, viewer: string): string | undefined {
  if (!isVerifiedHandoffOwner(viewer)) return undefined;
  refresh();
  const key = documentShareHandoffPrefix + id;
  const token = heldShareToken(key);
  if (token) {
    releaseShareToken(key);
    clearShareToken();
    try {
      stageVerifiedHandoff(key, token, handoffGeneration());
    } catch {
      console.warn('Could not save the document share handoff for reload.');
    }
    return token;
  }
  try {
    return readVerifiedHandoff(key, viewer);
  } catch {
    console.warn('Could not verify a saved document share handoff.');
    return undefined;
  }
}
