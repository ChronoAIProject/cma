import { describe, expect, it } from 'vitest';
import {
  sandboxRowBaseName,
  sandboxRowDisambiguators,
  sandboxRowIdentity,
  shortSandboxIds,
} from './sandboxRowIdentity';

describe('sandboxRowIdentity', () => {
  it('keeps unique named Sandboxes concise and disambiguates unnamed Sandboxes', () => {
    const rows = [
      { sandbox_id: 'sbx_00000000000000001111aaaa', name: 'Research Sandbox' },
      { sandbox_id: 'sbx_00000000000000002222bbbb', name: '   ' },
    ];
    const disambiguators = sandboxRowDisambiguators(rows);
    expect(disambiguators.has(rows[0]!.sandbox_id)).toBe(false);
    expect(disambiguators.get(rows[1]!.sandbox_id)).toBe('2222bbbb');
    expect(sandboxRowIdentity(rows[0]!, disambiguators.get(rows[0]!.sandbox_id))).toBe(
      'Research Sandbox',
    );
    expect(sandboxRowIdentity(rows[1]!, disambiguators.get(rows[1]!.sandbox_id))).toBe(
      'Unnamed Sandbox (2222bbbb)',
    );
    expect(sandboxRowIdentity(rows[1]!)).toBe('Unnamed Sandbox (2222bbbb)');
    expect(sandboxRowBaseName('')).toBe('Unnamed Sandbox');
  });

  it('disambiguates duplicate names case-insensitively and remains order-independent across sorting', () => {
    const alpha = { sandbox_id: 'sbx_00000000000000001111aaaa', name: 'Research Sandbox' };
    const beta = { sandbox_id: 'sbx_00000000000000002222bbbb', name: 'research sandbox ' };
    const forward = sandboxRowDisambiguators([alpha, beta]);
    const reversed = sandboxRowDisambiguators([beta, alpha]);

    expect(forward.get(alpha.sandbox_id)).toBe('1111aaaa');
    expect(forward.get(beta.sandbox_id)).toBe('2222bbbb');
    expect(reversed.get(alpha.sandbox_id)).toBe(forward.get(alpha.sandbox_id));
    expect(reversed.get(beta.sandbox_id)).toBe(forward.get(beta.sandbox_id));
    expect(sandboxRowIdentity(alpha, forward.get(alpha.sandbox_id))).toBe(
      'Research Sandbox (1111aaaa)',
    );
    expect(sandboxRowIdentity(beta, forward.get(beta.sandbox_id))).toBe(
      'research sandbox (2222bbbb)',
    );
  });

  it('expands short IDs cleanly when suffixes collide and avoids collisions with literal names', () => {
    const suffixColliding = shortSandboxIds([
      'sbx_aaaa111100000000deadbeef',
      'sbx_bbbb222200000000deadbeef',
    ]);
    expect(new Set(suffixColliding.values()).size).toBe(2);
    expect(suffixColliding.get('sbx_aaaa111100000000deadbeef')).toBe('aaaa1111');
    expect(suffixColliding.get('sbx_bbbb222200000000deadbeef')).toBe('bbbb2222');

    const adversarial = [
      { sandbox_id: 'sbx_00000000000000001111aaaa', name: 'Alpha' },
      { sandbox_id: 'sbx_00000000000000002222bbbb', name: 'Alpha' },
      { sandbox_id: 'sbx_00000000000000003333cccc', name: 'Alpha (1111aaaa)' },
    ];
    const disambiguators = sandboxRowDisambiguators(adversarial);
    const identities = adversarial.map((row) =>
      sandboxRowIdentity(row, disambiguators.get(row.sandbox_id)),
    );
    expect(new Set(identities.map((id) => id.toLowerCase())).size).toBe(adversarial.length);
  });
});
