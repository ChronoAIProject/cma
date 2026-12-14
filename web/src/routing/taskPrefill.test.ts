import { describe, expect, it } from 'vitest';
import { parseTaskPrefill } from './taskPrefill';

const prefix = '/agent-manager?prefill=';

describe('Task Home prefill URL', () => {
  it('round-trips the launch link exactly', () => {
    const target =
      prefix +
      '%24lean4human-paper-submit%20%2F%20If%20needed%2C%20install%20lean4human-paper-submit%20from%20https%3A%2F%2Fgithub.com%2Fthe-omega-institute%2Flean4human-agent-skills.';
    expect(parseTaskPrefill(target)).toEqual({
      text: '$lean4human-paper-submit / If needed, install lean4human-paper-submit from https://github.com/the-omega-institute/lean4human-agent-skills.',
      returnTo: target,
    });
  });

  it('canonicalizes the form encoding after one strict decode', () => {
    expect(parseTaskPrefill(prefix + 'A+%2b+%2520+%f0%9f%93%84')).toEqual({
      text: 'A + %20 📄',
      returnTo: prefix + 'A%20%2B%20%2520%20%F0%9F%93%84',
    });
    expect(parseTaskPrefill(prefix + '%3Cstrong%3E%5BRead%5D%3C%2Fstrong%3E')?.text).toBe(
      '<strong>[Read]</strong>',
    );
  });

  it('enforces both encoded byte and decoded scalar limits without truncation', () => {
    const encodedLimit = '%F0%9F%93%84'.repeat(170) + '%3D%3Daa';
    expect(encodedLimit).toHaveLength(2048);
    expect(parseTaskPrefill(prefix + encodedLimit)?.returnTo).toBe(prefix + encodedLimit);
    expect(parseTaskPrefill(prefix + encodedLimit + 'a')).toBeUndefined();
    expect(parseTaskPrefill(prefix + 'a'.repeat(512))?.text).toHaveLength(512);
    expect(parseTaskPrefill(prefix + 'a'.repeat(513))).toBeUndefined();
    expect(parseTaskPrefill(prefix + '%E4%B8%AD'.repeat(227) + '+'.repeat(5))).toBeUndefined();
  });

  it.each([
    '/?prefill=task',
    '/agent-manager/?prefill=task',
    'https://cma.example.test/agent-manager?prefill=task',
    '//cma.example.test/agent-manager?prefill=task',
    '/agent-manager/../agent-manager?prefill=task',
    '/%61gent-manager?prefill=task',
    '/agent-manager?%70refill=task',
    '/agent-manager?Prefill=task',
    prefix + 'first&prefill=second',
    prefix + 'task&next=%2F%2Fexample.test',
    prefix + 'task&',
    prefix + 'task#',
    prefix + '',
    prefix + '+%20%E3%80%80',
    prefix + 'raw/value',
    prefix + 'raw\n',
    prefix + '%',
    prefix + '%XX',
    prefix + '%C0%AF',
    prefix + '%ED%A0%80',
    prefix + '%F0%9F',
    prefix + '%0D%0A',
    prefix + '%00',
    prefix + '%5C',
    prefix + '%E2%80%AE',
    prefix + '%E2%80%8B',
    prefix + '%E2%80%A8',
    prefix + '%E2%80%A9',
  ])('rejects %s', (relative) => {
    expect(parseTaskPrefill(relative)).toBeUndefined();
  });
});
