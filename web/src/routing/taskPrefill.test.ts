import { describe, expect, it } from 'vitest';
import cases from '../../../api/crates/layer1-public/tests/fixtures/browser-auth-task-prefill.json';
import { parseTaskPrefill } from './taskPrefill';

describe('Task Home prefill URL', () => {
  it('round-trips the exact Lean4Human launch link', () => {
    const target =
      '/agent-manager?prefill=%24lean4human-paper-submit%20%2F%20If%20needed%2C%20install%20lean4human-paper-submit%20from%20https%3A%2F%2Fgithub.com%2Fthe-omega-institute%2Flean4human-agent-skills.';
    expect(parseTaskPrefill(target)).toEqual({
      text: '$lean4human-paper-submit / If needed, install lean4human-paper-submit from https://github.com/the-omega-institute/lean4human-agent-skills.',
      returnTo: target,
    });
  });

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
