# Frontend design system

This is the approved frontend design system. Use the approved `web/design/` references to guide composition, with Claude.ai and Linear as visual and layout benchmarks. The palette comes from `web/src/styles/design-platform.css`. The shared `web/src/ui/` implementations own control styling and behavior. Resolve mismatches in the shared implementation and its reviewed contract. See the frontend rules and rollout in [CLAUDE.md §7](../../CLAUDE.md#7-frontend-rules).

## Public reference whitelist

Review route and state prototypes privately before implementation. Publish the approved reference with or before implementation at a path below. Additional references require an approved whitelist amendment. In M6, the whitelist moves to `web/design/coverage.json`. Include the approved coverage entry with the reference, and map each route and state to a reference or a documented exemption.

- `web/design/SYSTEM.md`
- `web/design/references/workbench-quiet-studio.html`
- `web/design/references/html-preview-sidebar.html`
- `web/design/references/environments-v4.html`
- `web/design/references/eg-channel-studio.html`
- `web/design/references/taskhome.html`

Every reference uses 100% synthetic data. Exclude internal domains, private filesystem paths, real identifiers, email addresses, credentials, captured response bodies, and stack traces. Check visible text, HTML comments, script data, URLs, attributes, accessible names, hidden content, and clipboard payloads. Synthetic data must also avoid credential-shaped literals.

Each HTML reference is one file with a relative stylesheet link to `../../src/styles/design-platform.css`. Keep local layout styles in that file and use the real palette. Do not embed a substitute palette, load an external font, use a CDN, or fetch application data. Keep synthetic demonstration controls functional. Static examples must not imply an unavailable action.

## Reuse controls and keep one interaction library

Compose shared controls and feedback with safe display data and action callbacks. Use feature kits to compose domain-free controls for one feature. Put shared variants, their contracts, and their tests in `web/src/ui/`. Keep the live announcer there. Reuse shared native controls and use shared wrappers for interactions that need React Aria's keyboard or focus behavior. Keep skinned component libraries out of the application. See the library and import rules in [CLAUDE.md §7](../../CLAUDE.md#7-frontend-rules).

Write new styles as Tailwind utilities on the element they belong to. Use only the tokens of our theme, and use each color only in its own role. Do not introduce literal colors, copied theme values, page-specific palette variables, or overrides of palette definitions. Do not assemble class names from strings, because Tailwind only finds complete names in the source.
Preserve shared colors, borders, typography, control dimensions, and spacing through component APIs. Keep the variants of a shared component in one typed object of class strings inside that component.

The existing global sheets and CSS Modules are being converted one directory at a time. Convert a component completely and delete its sheet in the same pull request. Never style one component with both systems, and add no new sheet or module. Plain CSS remains only where there is no element of ours to carry a class: rendered Markdown, code highlighting, scrollbars, fonts, and keyframes. Keep it in `web/src/styles/`.

### Theme and lint

`web/src/styles/app.css` holds the theme and lists every converted file in an `@source` line. Tailwind reads only those files, and lint checks exactly the same ones. Add the line when you convert a file. Tailwind reads comments and names in code too, so a word such as `fixed` would become a global class. A unit test refuses that: choose another word. For a name in code, write `@source not inline('…')` if the class has another spelling, as `outline-1` for `outline`. If it has none, write `@source inline('…')`. While an old sheet still uses the name, exclude it all the same.

`web/index.html` links `app.css` before every other sheet. A rule of an unconverted page therefore wins over a utility of the same strength. `npm run check:styles` checks this order in the build.

A step is named by its size, such as `text-14` and `rounded-10`. Spacing counts in units of four pixels, so `p-3.5` is 14 px. Use the nearest step. Add a step only when several places need it, and state the reason in the pull request.

Write class strings in the attribute, or in a constant whose name ends in `Class` or `Classes`. Lint reads only those and refuses class names from anywhere else, such as a default value or an imported constant. Where a component spreads the rest of its props, take `className` out of the rest, or set `className` or `placement` after the spread. Use an inline `style` only for a value measured at run time.

A converted file imports no sheet of its own. Two exceptions remain: the sheets in `web/src/styles/`, most of which `App.tsx` loads, and the sheet of a library, such as the one of React Flow.

Do not use arbitrary values other than grid templates, relative `calc()` sizes, and safe areas. `eslint --fix` sorts the classes.

### Placement and overlays

Pass layout utilities to `placement`: margins, grid positioning, alignment, flex, order, insets, and inline sizes. An unconverted caller passes a module-local `styles.<name>Placement` class with the same limits. The shared component owns colors, borders, fonts, and focus treatments, and takes no `className`.

A shared component that needs a value of its own for one of these properties writes `base:` directly before the utility, as in `base:w-10` or `max-sidebar:base:w-11`. Instead of `size-8` it writes `h-8 base:w-8`. Such a class has no strength, so every caller wins. An old rule on a bare element, such as `nav button`, wins too. Margins have no such default, because the reset in `base.css` would win. Let the parent set the distance, with `gap`.

For React Aria overlays, use variants of React Aria's state attributes such as `data-entering:`, `data-focused:`, and `data-placement`. Portals preserve the classes. Use the shared layer tokens and variants for overlay presentation.

## Use soft hairlines with honest contrast

Use `--dsw-alias-border-l2` for quiet structural hairlines and neutral card, input, and panel perimeters. Use `--dsw-alias-border-l3` for intermediate separation or hover and `--dsw-alias-border-l4` for stronger neutral emphasis where the shared control requires it. A stronger level is not a blanket instruction to darken every border.

Text aliases such as `--dsw-alias-label-secondary` belong to text and glyphs. Never use text colors as borders. Use the existing semantic state and focus treatments for their intended roles. Keep the shared keyboard focus outline visible, including its offset, inside clipped and scrolling containers.

Resting neutral hairlines can be below 3:1 contrast. They are decorative and cannot be the only cue identifying an editable field, an action, or a selected state. Preserve readable labels, glyphs, helper text, and perceivable control shapes. A nearby label alone does not identify an input's bounds. Focus styling supplements the resting affordance.

Measure normal text at >=4.5:1 and necessary non-text control or state cues at >=3:1 against their actual adjacent colors. Check both themes and applicable hover, pressed, focus, invalid, disabled, pending, and read-only states. Do not claim that a decorative hairline meets the required-cue threshold.

## Preserve layout and safe presentation

Keep cumulative layout shift at **CLS <= 0.01** for the reviewed interaction sequence. Unchanged visible anchors must drift by no more than **1 CSS px**. Use stable scrollbar gutters on the actual scrollports. Reserve space for loading, metadata, errors, and changing controls before asynchronous data arrives. Keep overflow inside the intended container.

Do not insert queue-jumping "Checking" placeholders, centered checking banners, duplicate actions, or background-read feedback above existing content. Retain authorized content during a refresh. When there is no usable content, use the shared loading treatment inside the reserved content area. A genuine unavailable action uses a calm disabled state at its single existing entry without moving the layout.

Show safe human names and explanations. Keep internal IDs, provider and protocol terminology, transport metadata, raw errors, response bodies, and stack traces out of product text. Apply the safe projection before rendering, including modal portals, toasts, tooltips, accessible descriptions, attributes, and clipboard content. Keep raw operation identity inside the adapter or state owner.

## ToastRegion owns operation feedback

Mount exactly one `ToastRegion` at the application entry, outside route content. Use the existing shared toast store. Keep the stack outside document flow, above page chrome and below modal interactions. It must not move page content or duplicate a header or sidebar feedback bar.

Success toasts dismiss after four seconds of visible time. Pause that timer while the toast is hovered, contains focus, or the document is hidden. Info, warning, and error toasts persist until dismissed or invalidated. Put a continuing recovery action in persistent feedback or the resource UI. Background checks update existing state silently.

Bind feedback to the current viewer and relevant resource or operation. Invalidate stale messages when authority or resource state changes. An accepted request is not confirmed completion. Dismissing a toast hides its presentation without cancelling the operation or removing recovery access.

Use the shared polite and assertive announcement paths without duplicate announcements. Showing a toast does not take focus. If a focused toast disappears, recover focus to its available trigger or the current page heading. Retain visible dismiss controls and reduced-motion behavior. Do not add page-owned expiry timers or another toast library.

## Forms, inputs, and dialogs use shared contracts

Use the shared `Form`, `Input`, and `forms/FormField` contracts. Preserve native input semantics, associated labels, descriptions, validation state, and focus on the first available invalid field after submission. Place React Hook Form only in the approved form owners and shared adapters. Keep structured field validation separate from API-client response parsing.

Use the shared `Modal` wrapper for dialogs and its React Aria Components behavior. Give every dialog an accessible name. Preserve Escape behavior, focus containment, return focus, and focus recovery when content removes the active control. Covered controls must be inert. `aria-hidden` alone does not remove controls from keyboard navigation.

Preserve drafts when the shared dialog contract calls for retention. A closed retained dialog must not expose interactive controls. Use shared Button variants for actions and disclosures, with accurate expanded state and a valid controlled element. Empty reserved slots remain blank and inert.

## M4 server-state read paths

1. **Domain queries.** Use domain hooks in `web/src/data/<domain>/` for request-response reads, lists, and pagination. The domain owns mutations and reusable query options. For imperative reads, the M4 path uses `queryClient.fetchQuery` with those options. If a mutation needs a fresh read, cancel the relevant in-flight query, then fetch with `staleTime: 0`.
2. **Long-lived polling.** Use the shared `usePolledQuery` policy for resources that need repeated observation. The polling owner manages cadence, retries, and subscription lifetime. Keep transport authorization independent of polling and tab focus.
3. **Live transport.** Agent streaming, journal storage, replay, and command recovery keep their transport-owned network, storage, and cancellation lifetimes. Apply live observations to the query cache only through a bridge that checks the originating authority when it queues and applies each observation.

Use the current domain hooks and shared read runtime until their replacements land. Keep bare network calls, client construction, and polling out of pages. Preserve authority checks, cancellation lifetimes, and the existing transport exceptions during migration. The API client owns transport parsing.

Keep TanStack Query imports within the data layer and its existing provider and test exceptions. Keep shared client state and browser storage access in `web/src/state/`, with Zustand in that layer. Component-local state stays with its component. Keep shareable view state in the route. M5 defines shareable values through the `search` and `hash` fields of `routing/table.ts`.

## Retire tests that enforce a superseded design

Review test dispositions in the redesign PR. List the tests removed or changed, the superseded assertions, and their replacement or retained coverage.

When a test mixes obsolete presentation with useful behavior, preserve or move the useful assertions before removing the old expectation. Retain coverage for authorization, safe display, command identity, uncertain outcomes, recovery receipts, draft retention, cancellation, keyboard access, focus, and layout stability. Do not skip suites, loosen budgets, remove sentinels, or lower coverage to obtain a pass.

Add or update regression checks for the new contract. Run the affected behavioral and visual checks. Keep broad test consolidation in its separately reviewed scope.

## Review the whole page

Before reporting any UI change, inspect the actual whole page at **1440 x 900 first**, then **390 x 844**, in light and dark. A cropped component screenshot does not replace the whole-page check. Component work also gets its catalogue checks and inspection in the intended page composition.

1. Check the alignment baseline. Compare the sidebar, page heading, content column, card edges, and action rows. Preserve shared gutters and unchanged anchors through loading and state changes.
2. Check for dead controls and filler copy. Every visible action must work or have a useful disabled-state explanation. Remove fake actions, redundant instructions, and temporary checking copy. Give each operation one entry. Remove duplicate or empty page, panel, and card toolbars.
3. Check unified fonts. Use the shared family and type hierarchy for headings, body text, metadata, fields, and buttons. Check weight, line height, truncation, and the larger-text setting without introducing a local font.
4. Check the real palette and soft hairlines. Confirm real design-platform tokens, correct border roles, readable states in both themes, and complete keyboard focus outlines.

Exercise pointer and keyboard interactions, focus removal, long content, reduced motion, errors, and supported permission states. Measure CLS and unchanged anchors across the real state sequence. Capture evidence for the reviewed revision and report any unresolved check explicitly. Keep raw measurements and review records outside the public design whitelist.

### Visual lint in M6

The planned visual lint suite covers approved route and fixture states at both viewport sizes in both themes. Its baseline can only tighten. The rules check heading hierarchy (R1), isolated ghost actions in cards (R2), duplicated or crowded headings (R3), empty-state area and truncation (R4), overly bright surfaces in dark mode (R5), obscured text (R6), and layout shift and border token roles (R7).

Use the whole-page review above until these checks run. Once active, use the automated results for measured rules and manual review for composition and interactions outside their coverage. The M6 design coverage check pairs the approved reference with the application at the same viewport and compares landmarks, headings, accessible control names, and key geometry.
