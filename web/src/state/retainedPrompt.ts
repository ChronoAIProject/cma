import { readRetainedPromptIntent } from '../agent/transport/journal';
import { tabStorage } from './persisted';

export function hasRetainedPromptIntent(viewer: string, agent: string): boolean {
  try {
    return readRetainedPromptIntent(tabStorage(), viewer, agent) !== undefined;
  } catch {
    // A blocked or unreadable journal cannot confirm an intent for this viewer.
    return false;
  }
}
