# Frontend design system

This document defines the frontend design system under [CLAUDE.md §7](../../CLAUDE.md#7-frontend-design-authority).

Use this document and the approved references in `web/design/` for frontend visual and interaction decisions. Claude.ai and Linear are the visual and layout benchmarks. The application's real palette, shared controls, and public behavior contracts remain binding.

The values in `web/src/styles/design-platform.css` are the palette authority. The implementations in `web/src/ui/` own shared control behavior and styling. References show the approved composition of those controls. Resolve a mismatch through the shared implementation and its reviewed contract.

## Public reference whitelist

These paths are the whitelist for finalized public design assets. Each visual reference requires approval before it can guide implementation.

- `web/design/SYSTEM.md`
- `web/design/references/workbench-quiet-studio.html`
- `web/design/references/html-preview-sidebar.html`
- `web/design/references/environments-v4.html`
- `web/design/references/eg-channel-studio.html`
- `web/design/references/taskhome.html`

Keep finalized design references under `web/design/` only. Do not add design documents at the repository root or under `docs/`. Additional references require an approved whitelist amendment. Local amendment proposals, review notes, measurement logs, recordings, and implementation plans are not public design assets.

Every reference uses 100% synthetic data. Exclude internal domains, private filesystem paths, real identifiers, email addresses, credentials, captured response bodies, and stack traces. Check visible text, HTML comments, script data, URLs, attributes, accessible names, hidden content, and clipboard payloads. Synthetic data must also avoid credential-shaped literals. Do not bypass secret scanning.

Each HTML reference is one file with a relative stylesheet link to `../../src/styles/design-platform.css`. Its local layout styles consume the real palette. Do not embed a substitute palette, load an external font, use a CDN, or fetch application data. Keep synthetic demonstration controls functional. Static examples must not imply an unavailable action.

## Reuse controls and keep one interaction library

Reuse `web/src/ui/` before adding a control or feedback presentation. Pages compose shared controls and supply safe display data and action callbacks. They do not copy a control, implement a competing feedback system, or override a control's colors, borders, fonts, dimensions, or focus treatment for one page. A shared variant belongs in the shared component with its contract and tests.

React Aria Components (version as in `web/package.json`) is the only unstyled interaction-primitive library. Keep its imports and the live announcer inside `web/src/ui/`. Do not add Radix UI, another headless library, or a skinned component library. Existing shared native controls remain reusable. Use React Aria Components through shared wrappers for interactions that need its behavior, rather than building page-local keyboard or focus machinery.

Put all new or rebuilt application styles in colocated `*.module.css`. Add zero new global CSS, global selectors, or `:global` escapes. Do not extend a legacy global sheet to style a new page. Migrate legacy styling within its assigned scope while preserving shared control contracts. Static HTML reference styles stay inside the reference file and do not authorize application-global CSS.

Use the existing semantic design tokens. Do not introduce literal colors, copied theme values, page-specific palette variables, or overrides of palette definitions. Preserve the shared font family, type hierarchy, control sizes, and spacing through component APIs.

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

## Data reads have one scheduling owner

Route application data reads through domain hooks in `web/src/data/` and the shared `readScheduler` API. Reuse `useScheduledRead`, `watchRead`, or `readOnce` as appropriate. The existing API client owns transport parsing. Pages and UI components must not issue bare `fetch`, including aliased or indirect calls, or build local polling and retry engines.

The shared runtime owns semantic read identity, authority admission, deduplication, caching, cancellation, deadlines, retry spacing, and foreground behavior. Preserve authority epochs and cancellation lifetimes. Dispose subscriptions on unmount and reject stale results after access or identity changes. Do not create an independent scheduler per page or change cadence to hide a UI problem.

Keep TanStack Query imports within the data layer and its existing provider and test exceptions. Keep shared client state and browser storage access in `web/src/state/`, with Zustand in that layer. Component-local state stays with its component; shareable view state stays in the route.

Existing Agent streaming, journal storage, replay, and command recovery retain their transport-owned network, storage, and cancellation lifetimes. These are not permission for a new page read path. Preserve the existing lint-scoped exceptions for stop announcements, per-turn submission state, retained-input recovery, and readiness visibility handling as their owners migrate them. Do not add a generic stream-to-query bridge without an authority-safe contract that checks observations both when queued and when applied.

## Retire tests that enforce a superseded design

A deliberate redesign updates or deletes tests that require the old presentation in the same change. Examples include assertions for removed banners, duplicate controls, obsolete spacing, or superseded screenshots. An old snapshot does not override the approved design.

Include the test-prune inventory in the redesign review, or reuse an existing reviewed inventory that covers the change. Record the keep, update, move, or delete disposition for each affected test, the obsolete assertion, the approved replacement behavior, and where any retained behavior is tested. Reviewers can approve the inventory in the same pull request as the redesign. Keep private evidence outside the repository.

When a test mixes obsolete presentation with useful behavior, preserve or move the useful assertions before removing the old expectation. Retain coverage for authorization, safe display, command identity, uncertain outcomes, recovery receipts, draft retention, cancellation, keyboard access, focus, and layout stability. Do not skip a suite, loosen a budget, remove sentinel coverage, or reduce coverage requirements to obtain a pass.

Add or update regression checks for the new contract. Run the affected behavioral checks and visual comparisons. Record deletions and replacement coverage in the change description. Broad test consolidation follows its separate reviewed scope and cannot become an incidental redesign cleanup.

## Complete the whole-page five-point check

Before reporting any UI change, inspect the actual whole page at **1440 x 900 first**, then **390 x 844**, in light and dark. A cropped component screenshot does not replace the whole-page check. Component work also gets its catalogue checks and inspection in the intended page composition.

1. Check the alignment baseline. Compare the sidebar, page heading, content column, card edges, and action rows. Preserve shared gutters and unchanged anchors through loading and state changes.
2. Check for dead controls and filler copy. Every visible action must work or have an honest disabled state with a useful explanation. Remove decorative fake actions, redundant instructions, and temporary checking copy. Keep one entry for each action.
3. Check unified fonts. Use the shared family and type hierarchy for headings, body text, metadata, fields, and buttons. Check weight, line height, truncation, and the larger-text setting without introducing a local font.
4. Check for double toolbars. Give each operation one action location. Remove repeated page, panel, and card toolbars that expose the same controls or consume empty space.
5. Check the real palette and soft hairlines. Confirm real design-platform tokens, correct border roles, readable states in both themes, and complete keyboard focus outlines. Text colors must not become borders.

Exercise pointer and keyboard interactions, focus removal, long content, reduced motion, errors, and supported permission states. Measure CLS and unchanged anchors across the real state sequence. Capture evidence for the reviewed revision and report any unresolved check explicitly. Keep raw measurements and review records outside the public design whitelist.
