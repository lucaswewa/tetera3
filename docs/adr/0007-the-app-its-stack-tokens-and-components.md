# ADR-0007: The app: its stack, tokens and components

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.03
- **Amended:** 2026-12-22, by P0.03, for P1.10. M1's client is P1.10's own, over the Thing Descriptions and `fetch` (ADR-0022), so `openapi-fetch` went; `openapi-typescript` stays, for `npm run gen`.
- **Amended:** 2026-12-24, by P0.03, after P1.30. The dialog is our own, on reka-ui's focus scope and scroll lock, as reka-ui's dialog kept every one it had closed; a select's list leaves the page's pointer to that lock, for the same reason (the consequences).
- **Amended:** 2026-12-31, by P4.00, for M4. OpenSeadragon 6.1, for P4.09's deep-zoom viewer, joins what ships, under BSD-3-Clause, with its notice in `THIRD_PARTY_NOTICES.md`.

## Context

- **The goal asks for** Vue 3, TypeScript, Vite, Pinia, reka-ui and Material Symbols, with OScope's themes and accents ([goal.md](../goal.md)). The plan adds Vue Router, Vitest, Playwright and axe (plan §4.5), and screenshots and axe on every page from the first (plan §2, principle 7).
- **The owner decided (Q13)** on OScope's tokens, with an accent the user chooses, magenta among them, as microscope's ADR-0047 had it.
- **Tetera's `web/src/ui` already holds OScope's look** as tokens, measured from OScope's running app, with the nine accents microscope's owner chose. A test there reads the stylesheet and measures every pair of colours that may meet. Its components, on reka-ui, had been tested in a browser for M4.
- **M1's app phases** (P1.10–P1.12, P1.20–P1.28) build on this phase alone, in parallel, each in folders of its own. They can't add a dependency or change a token.

## Decision

**1. The stack,** pinned exactly and resolved with `npm --before`, so each version is at least two weeks old:

| Role | Packages |
|---|---|
| The app | vue 3.5, vue-router 5.6, pinia 4.1, reka-ui 2.12, @material-symbols/svg-300 0.50 |
| M4's deep zoom | openseadragon 6.1, for P4.09's viewer, added by M4's kickoff (P4.00) |
| M1's client | openapi-typescript 7.13 (P1.00's `npm run gen`). P1.10's client is its own, over the Thing Descriptions and `fetch` (ADR-0022), so openapi-fetch 0.17, put here for it, went |
| Build and check | vite 8.4 with @vitejs/plugin-vue, typescript 6.0 with vue-tsc and @vue/tsconfig |
| Tests | vitest 5.1 on happy-dom; @playwright/test 1.65 in Chromium's headless shell; @axe-core/playwright 4.14 |
| Lint | eslint 10 with typescript-eslint, eslint-plugin-vue and eslint-config-prettier; prettier 3.10 |

- TypeScript stays at 6.0. Its 7.x is the native compiler, which typescript-eslint and vue-tsc don't take yet.
- **@vue/test-utils is left out:** its js-beautify brought five moderate advisories. Unit tests mount components with Vue's own `createApp`, through `src/ui/testing.ts`.

**2. Licences, in two tiers,** by the owner's word of 2026-12-21, as in Tetera:

- **What ships** in the built app follows `deny.toml`'s list, with 0BSD and MIT-0 read as public domain. tslib (0BSD), under reka-ui, is the one so far.
- **The tools,** which build and check the app and don't ship, may also be:
  - MPL-2.0, unmodified: axe-core, @axe-core/playwright, and lightningcss under Vite;
  - BlueOak-1.0.0: minimatch and @isaacs/nonrecursive-glob-match under ESLint;
  - Python-2.0: argparse under openapi-typescript.
- Anything else goes to the owner first.

**3. Tokens** are CSS custom properties on the root, in `src/theme/tokens.css`, ported from Tetera with OScope's values. Nothing else in `src/` writes a colour: a test refuses one.

- **A colour is a role,** written `light-dark(light, dark)`.
- **The theme** is the root's `color-scheme`. Without `data-theme` it is `light dark`, so the page follows the computer with no script; `data-theme` names one scheme.
- **The accent** is the root's `data-accent`, one of nine, magenta by default:
  - magenta, amaranth, violet;
  - fern, mantis, hunter;
  - midnight, dusk, harbor.

  Each accent gives its fill, what is written on the fill, its text colour in each scheme, and the shade its fill moves towards under the pointer. The rest is mixed from the fill.
- **Sizes are compact,** OScope's: 40 px controls, 30 px where several share a row, 14 px text. Type, spacing and controls are in `rem`; hairlines, corners and the focus ring are in `px`. No target is under 24 px.
- **The focus ring** is 2 px of the accent's text colour, 2 px away. Under `prefers-reduced-motion`, nothing moves.

**4. Contrast is proven, not looked at.**

- `src/theme/pairs.ts` names every pair of colours that may meet.
- A test reads `tokens.css` as a browser would (`var()`, `light-dark()`, `color-mix(in srgb)`) and measures each pair, in both schemes with each accent:
  - text needs 4.5 to 1;
  - a line that marks a control needs 3 to 1.
- A pair that isn't named isn't promised.

**5. The theme is chosen before the app mounts.**

- The look, `{ theme, accent }`, is kept in `localStorage` under `tetera.look`.
- An inline script in `index.html` applies it before the first paint. A test runs that script for every kept value and holds it to `src/theme/theme.ts`'s reading.
- The Pinia store `useLook` (`src/theme/store.ts`) reads it again, keeps what is chosen, and knows the scheme in use.

**6. Components are our own, in `src/ui`, on reka-ui** where the browser has no widget to style:

- **On reka-ui:** select, switch, tooltip, tabs and accordion; the dialog on its focus scope and its scroll lock.
- **The browser's own:** buttons, number fields and sliders.
- **Only `src/ui` imports reka-ui:** a lint rule refuses it elsewhere. Popups go to `<body>`, styled by `src/ui/layer.css`.
- **The set:**
  - Button and IconButton, in four kinds: primary, outlined, danger and bare;
  - Field, which labels and describes the control in it;
  - NumberField, with a unit and, as a stepper, a button each way;
  - Select, Switch and Slider;
  - Dialog, Notice and Tooltip;
  - Tabs, Accordion with AccordionSection, Card, and DirectionPad (the D-pad).
- **Every control takes the same five props:** `id`, `label`, `disabled`, `readonly` and `invalid`. Its value is its `v-model`.
- **Icons:** Material Symbols, outlined at weight 300, imported as SVG text into the registry `src/ui/icons.ts`. A name not there fails the type check, and nothing is fetched at run time.

**7. The component gallery** is at `#/dev/gallery`, in development builds only, and shows every component in every state.

- Its screenshots in Chromium are the baselines: the gallery, a dialog and a select's open list, each in both themes. They are named by browser and system and kept in `web/e2e/gallery/`.
- A pixel may differ by a threshold of 0.01.
- axe runs on each. Over an open select's list it runs on the list alone, as the list hides the page from a screen reader.

**8. Ports:**

- Vite's dev server is on 5080.
- The end-to-end tests run it on a port the system picks, asked once in `playwright.config.ts` and inherited by the workers.

**9. `main.ts` mounts the shell from `src/app/index.ts` once P1.11 adds it,** found by `import.meta.glob` so that `main.ts` needs no edit:

- the file exports `root`, a component, and optionally `install(app)`, which adds its router;
- until then, the app is a placeholder page.

**10. The gate:** `gate pr` runs four npm scripts in `web/`:

- `lint` (ESLint and Prettier);
- `typecheck` (vue-tsc);
- `test` (Vitest);
- `e2e` (Playwright, with its screenshots and axe), with `--update-snapshots=none`, so that a missing baseline fails.

A missing `node_modules` fails each step with what to run.

## Consequences

- **A token that loses contrast fails by name,** in either scheme, with any accent. Breaking `--text-muted` on purpose failed 10 tests, each naming its pairs.
- **A change to the look shows,** in the contrast test or in the baselines.
  - The baselines are one system's pictures: this laptop's, in Chromium 159's headless shell, with Windows' fonts.
  - `npm run e2e:update` makes them again, to be looked at before they are committed.
- **M1's phases depend on these packages and tokens** without touching them:
  - a phase that needs another package or token says so in its notes, and the next kickoff adds it;
  - a phase adding an icon to `src/ui/icons.ts` needs the same.
- **The app needs a browser from 2024 or later** for `light-dark()` and `color-mix()`. The build targets Chromium 123 and its peers, so lightningcss leaves the tokens as written.
- **A read-only select's opening keys and presses are stopped before reka-ui sees them.** On happy-dom, reka-ui 2.12 opens on a key though `open` is held shut. In Chromium, its press keeps a click from focusing the field. A unit test and a browser test hold it.
  - The guard is a native listener, not a Vue handler. Vue lets an event go by a later handler of its own that was attached in the millisecond the event was first seen. So a Vue handler placed before a library's own, on the same path, can hide from it a key pressed as the component is drawn.
- **The dialog is our own, on reka-ui's focus scope and scroll lock, and a select's list doesn't make the page inert of its own.** reka-ui 2.12's layers read what is open over what through Vue's reactivity, with each layer's element as a key, and Vue 3.5 keeps such a key after its layer has gone: P1.30's soak found every closed dialog still held.
  - `src/ui/modal.ts` keeps the order of what is open with no such key, and hides the page from a screen reader as reka-ui's dialog did. The dialog draws what reka-ui's drew, and every baseline stayed as it was.
  - A list chosen from by the pointer, and a tooltip pressed while shown, are kept so still, until reka-ui reads its layers another way. `e2e/gallery/leak.spec.ts` counts the page's nodes and listeners over twenty openings of each.
- **Unit tests wait for what should come** with `until`, in `src/ui/testing.ts`, and never for a number of ticks.

## Alternatives considered

- **Microscope's tokens** (two layers, `data-theme` with a value for every theme): the same look, but the dark values written twice. Tetera's `light-dark()` follows the computer with no script.
- **@vue/test-utils:** the usual choice, but it brought advisories through js-beautify. Our own mount, of 80 lines, instead.
- **A component library** (PrimeVue, Vuetify): its look would show through OScope's.
- **The installed Edge** for Playwright, with no download: it updates itself and would move the baselines. Playwright's pinned Chromium doesn't.
- **jsdom** for the unit tests: heavier. happy-dom runs reka-ui's components, except the arrow keys between tabs, which the browser's spec covers.
