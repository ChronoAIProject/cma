import { describe, expect, it } from 'vitest';
import { triggerContent } from '@cma/client';
import { blankContent, resultSentence, reuseExplanation, validateStep } from './model';
import { validateSourceDraft } from './sourceDraft';
import { content, profiles } from './fixtures';

describe('Trigger publisher validation', () => {
  it('rejects a wire-valid blank title when validating the presentation step', () => {
    const draft = blankContent();
    expect(triggerContent(draft)).toEqual(draft);
    expect(validateStep(2, draft, {})).toHaveProperty(['presentation.title']);
  });

  it('accepts the inline default and validates legacy target revisions', () => {
    expect(validateStep(0, blankContent(), {})).toEqual({});
    expect(validateStep(0, content, profiles)).toEqual({});
    expect(
      validateStep(0, content, {
        ...profiles,
        workspace: { ...profiles.workspace, public: false },
      }),
    ).toEqual({
      'target.workspace_profile': 'Make this profile public before publishing a Trigger.',
    });
    expect(
      validateStep(0, content, { ...profiles, agent: { ...profiles.agent, revision: 5 } }),
    ).toHaveProperty('target.agent_profile');
  });
  it('matches server byte limits and HTTPS placement rules', () => {
    const invalid = {
      ...content,
      presentation: {
        ...content.presentation,
        title: 'x'.repeat(121),
        description: 'x'.repeat(2001),
        signup_hint: 'x'.repeat(201),
      },
      first_message: 'x'.repeat(32769),
    };
    expect(Object.keys(validateStep(2, invalid, profiles))).toEqual([
      'presentation.title',
      'presentation.description',
      'first_message',
      'presentation.signup_hint',
    ]);
    expect(
      validateSourceDraft({ label: '', source_url: 'https://example.org/release#intro' }, 0),
    ).toBeUndefined();
    for (const source of [
      'not a URL',
      'http://example.com',
      'https://user:password@example.com',
      `https://example.com/${'x'.repeat(512)}`,
      `https://example.com/${'é'.repeat(100)}`,
    ])
      expect(validateSourceDraft({ label: 'README', source_url: source }, 0)).toBeDefined();
    expect(
      validateSourceDraft({ label: 'é'.repeat(41), source_url: 'https://example.com' }, 0),
    ).toBeDefined();
  });
  it('explains all three reuse levels using only the visitor resources', () => {
    expect(reuseExplanation({ ...content.reuse, sandbox: 'always_new' })).toContain(
      'new Sandbox, Workspace, and Agent',
    );
    expect(reuseExplanation({ ...content.reuse, workspace: 'always_new' })).toContain(
      'new Workspace and Agent',
    );
    expect(reuseExplanation({ ...content.reuse, agent: 'always_new' })).toContain(
      'starts a new Agent',
    );
    expect(reuseExplanation(content.reuse)).toContain('chooses whether to continue');
    expect(reuseExplanation({ ...content.reuse, agent: 'resume_existing' })).toContain(
      'continues their previous Agent',
    );
    expect(resultSentence(profiles)).toBe(
      'Visitors get Codex in a trureturing workspace inside a Standard sandbox that reaches github.',
    );
  });
});
