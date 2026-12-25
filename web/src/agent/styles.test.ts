import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';

function sheet(name: string): CSSRuleList {
  const element = document.createElement('style');
  element.textContent = readFileSync(resolve(process.cwd(), 'src/agent', name), 'utf8');
  document.head.append(element);
  const rules = element.sheet!.cssRules;
  element.remove();
  return rules;
}

function declaration(rules: CSSRuleList, selector: string): CSSStyleDeclaration {
  const rule = Array.from(rules).find(
    (candidate) => candidate instanceof CSSStyleRule && candidate.selectorText === selector,
  );
  expect(rule, selector).toBeDefined();
  return (rule as CSSStyleRule).style;
}

/** The cards between the conversation and the message box, from the top of the screen down. */
function onScreen(cards: readonly string[]) {
  const style = document.createElement('style');
  style.textContent = readFileSync(
    resolve(process.cwd(), 'src/agent/TurnLayout.module.css'),
    'utf8',
  );
  const stack = document.createElement('div');
  stack.className = 'inputStack';
  for (const card of [...cards, 'composer'])
    stack.append(Object.assign(document.createElement('div'), { className: card }));
  document.body.append(style, stack);
  const order = (card: Element) => Number(getComputedStyle(card).order || 0);
  const names = [...stack.children]
    .sort((left, right) => order(left) - order(right))
    .map(({ className }) => className);
  if (getComputedStyle(stack).flexDirection === 'column-reverse') names.reverse();
  style.remove();
  stack.remove();
  return names;
}

it('keeps the order of the other cards when a message joins them', () => {
  const others = ['funding', 'queuedMessages', 'unappliedQueuedEdits'];
  expect(onScreen(others)).toEqual([...others, 'composer']);
  const joined = ['funding', 'messagesPlacement', 'queuedMessages', 'unappliedQueuedEdits'];
  expect(onScreen(joined)).toEqual([...joined, 'composer']);
  expect(onScreen(['messagesPlacement'])).toEqual(['messagesPlacement', 'composer']);
});

describe('conversation geometry with readable labels', () => {
  it('draws one rounded Composer box with a bounded scrolling draft', () => {
    const rules = sheet('Composer.css');
    const box = declaration(rules, '.agent-composer__box');
    expect(box.getPropertyValue('border-radius')).toBe('18px');
    expect(box.getPropertyValue('border')).toBe('1px solid var(--dsw-alias-border-l2)');
    expect(box.getPropertyValue('background')).toBe('var(--dsw-specific-menu)');
    expect(box.getPropertyValue('box-shadow')).toBe('var(--dsw-shadow-lv1), var(--dsw-shadow-lv3)');
    const field = declaration(rules, '.agent-composer textarea');
    const layout = sheet('TurnLayout.module.css');
    const growing = Array.from(layout).find(
      (rule): rule is CSSMediaRule =>
        rule instanceof CSSMediaRule && rule.conditionText === '(height > 440px)',
    );
    if (!growing) throw new Error('Composer auto-grow media rule is missing');
    const draft = declaration(growing.cssRules, '.composerDraft');
    expect(draft.getPropertyValue('--composer-draft-min-height').replace(/\s/g, '')).toBe(
      'calc(72px-var(--composer-draft-inset,var(--space-3)))',
    );
    expect(draft.getPropertyValue('height').replace(/\s/g, '')).toBe(
      'clamp(var(--composer-draft-min-height,72px),var(--composer-draft-height,72px),calc(min(240px,32vh)-var(--composer-draft-inset,var(--space-3))))',
    );
    expect(declaration(layout, '.composerDraft').getPropertyValue('margin-block-end')).toBe(
      'var(--space-1)',
    );
    expect(field.getPropertyValue('resize')).toBe('none');
    expect(field.getPropertyValue('overflow-y')).toBe('auto');
    expect(field.getPropertyValue('padding')).toBe('12px var(--space-4) 6px');
    expect(field.getPropertyValue('font-size')).toBe('15px');
    expect(field.getPropertyValue('line-height')).toBe('24px');
    expect(
      declaration(rules, '.agent-composer textarea::placeholder').getPropertyValue('color'),
    ).toBe('var(--dsw-alias-label-caption)');
    const controls = declaration(rules, '.agent-composer__controls');
    expect(controls.getPropertyValue('display')).toBe('flex');
    expect(controls.getPropertyValue('height')).toBe('44px');
    expect(controls.getPropertyValue('flex-wrap') || 'nowrap').toBe('nowrap');
  });

  it('uses 34px action circles with 44px mobile targets and a neutral empty state', () => {
    const rules = sheet('Composer.css');
    const submit = declaration(rules, '.agent-composer .agent-composer__submit');
    expect(submit.getPropertyValue('width')).toBe('34px');
    expect(submit.getPropertyValue('height')).toBe('34px');
    expect(submit.getPropertyValue('border-radius')).toBe('50%');
    const empty = declaration(rules, '.agent-composer .agent-composer__submit:disabled');
    expect(empty.getPropertyValue('background')).toBe('var(--dsw-alias-bg-layer-2)');
    expect(empty.getPropertyValue('opacity')).toBe('1');
    const media = Array.from(rules).find(
      (rule) => rule instanceof CSSMediaRule && rule.conditionText === '(max-width: 30rem)',
    ) as CSSMediaRule;
    const narrow = declaration(media.cssRules, '.agent-composer .agent-composer__submit');
    expect(narrow.getPropertyValue('min-width')).toBe('44px');
    expect(narrow.getPropertyValue('height')).toBe('44px');
    const stop = declaration(rules, '.agent-composer .agent-composer__submit--stop');
    expect(stop.getPropertyValue('background')).toBe('var(--dsw-alias-workspace-control-bg)');
  });
});
