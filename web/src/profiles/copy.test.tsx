import { expect, it } from 'vitest';
import { profileFailure } from './failure';

it('turns public validation extensions into field-level sentences without exposing machine codes', () => {
  const failure = profileFailure({
    status: 422,
    code: 'profile_invalid',
    field: 'system_prompt',
    reason: 'system_prompt_too_long',
  });
  expect(failure.fields).toEqual({
    systemPrompt: 'Shorten the system prompt to fit 32 KB of text.',
  });
  expect(failure.uncertain).toBe(false);
  expect(failure.message).not.toMatch(/\b[a-z]+_[a-z_]+\b/);
});

it('associates named secret refusals with environment fields without needing their values', () => {
  const failure = profileFailure({
    status: 422,
    code: 'profile_public_refused',
    field: 'environment_variables.SERVICE_CONFIGURATION',
    reason: 'secret_like_environment_value',
  });
  expect(failure.fields).toEqual({
    environmentVariables:
      'Remove the sensitive value for SERVICE_CONFIGURATION before making this profile public.',
  });
  expect(failure.message).toBe(failure.fields.environmentVariables);
  expect(failure.uncertain).toBe(false);
  const unavailable = profileFailure({ status: 503, code: 'profile_secret_scanner_unavailable' });
  expect(unavailable.message).toBe(
    'Environment values could not be checked. This profile was not published publicly.',
  );
  expect(unavailable.uncertain).toBe(true);
});
