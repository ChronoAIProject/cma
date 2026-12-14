import { describe, expect, it } from 'vitest';
import cases from '../../../api/crates/layer1-public/tests/fixtures/browser-auth-task-prefill.json';
import { parseTaskPrefill } from './taskPrefill';

describe('Task Home prefill URL', () => {
  it.each(cases)('$name', ({ target, canonical }) => {
    const parsed = parseTaskPrefill(target);
    if (canonical === null) {
      expect(parsed).toBeUndefined();
    } else {
      const expected = new URL(canonical, 'https://cma.example.test');
      expect(parsed).toEqual({
        text: expected.searchParams.get('prefill'),
        returnTo: canonical,
      });
    }
  });
});
