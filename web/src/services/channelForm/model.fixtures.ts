import { newChannelDraft, object, type Fields } from './model';

export function fixtureProfile(owner: string, model = 'gpt-6'): Fields {
  const profile = object(newChannelDraft(owner).profile);
  return { ...profile, model: { ...object(profile.model), model } };
}
