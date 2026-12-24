import { ApiError } from '@cma/client';
import { expect, it } from 'vitest';
import { errorMessage, messageError } from './controllerError';

it.each([
  [422, 'invalid_response_input', /^The Agent can’t take this message\./],
  [409, 'agent_command_not_admissible', /^The Agent didn’t take this message\./],
  [409, 'agent_command_admission_conflict', /while your message was on its way\.$/],
  [422, 'agent_command_key_conflict', /^CMA may already have received this message\./],
  [404, 'response_not_found', /^You can’t reach this Agent right now\./],
])('says what %i %s means for a message, and only for a message', (status, code, words) => {
  const error = new ApiError(status, 'From the server', code);
  expect(messageError(error)).toMatch(words);
  // Stop, approvals and the live updates get the same codes.
  expect(errorMessage(error)).not.toMatch(words);
});

it.each([401, 403, 500])('says the same about a message for %i', (status) => {
  const error = new ApiError(status, 'From the server');
  expect(messageError(error)).toBe(errorMessage(error));
});
