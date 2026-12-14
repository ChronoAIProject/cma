import { expect, it } from 'vitest';
import { withinStyleRuleBudget } from './htmlPreviewPolicy';

it('counts nested media, supports, style, and keyframe rules against the same budget', () => {
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(`
    @media all {
      @supports (display: grid) {
        section { & p { color: blue; } }
      }
    }
    @keyframes fade {
      from { opacity: 0; }
      to { opacity: 1; }
    }
  `);

  expect(sheet.cssRules).toHaveLength(2);
  expect(withinStyleRuleBudget(sheet.cssRules, 7)).toBe(true);
  expect(withinStyleRuleBudget(sheet.cssRules, 6)).toBe(false);
});
