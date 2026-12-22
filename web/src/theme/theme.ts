// The schemes and the accents the tokens offer (ADR-0007). tokens.css styles each accent
// under `[data-accent]`, and a test holds the two lists to each other.

/** The two schemes, as `color-scheme` and `light-dark()` know them. */
export const SCHEMES = ['light', 'dark'] as const

/** The accents, by the name `data-accent` takes; the first is the default, the root's own. */
export const ACCENTS = [
  'magenta',
  'amaranth',
  'violet',
  'fern',
  'mantis',
  'hunter',
  'midnight',
  'dusk',
  'harbor',
] as const

export type Accent = (typeof ACCENTS)[number]

/** The themes: the computer's scheme, or one named. */
export const THEMES = ['system', 'light', 'dark'] as const

export type Theme = (typeof THEMES)[number]

export type Scheme = (typeof SCHEMES)[number]

/** What the reader chose: a theme and an accent. */
export interface Look {
  readonly theme: Theme
  readonly accent: Accent
}

/** The look until one is chosen. */
export const DEFAULT_LOOK: Look = { theme: 'system', accent: 'magenta' }

/** Where the browser keeps the look, as JSON: the store's and `index.html`'s first lines'. */
export const LOOK_KEY = 'tetera.look'

/** The look kept as `text`, each part the default if it isn't one offered. */
export function readLook(text: string | undefined): Look {
  let kept: unknown
  try {
    kept = JSON.parse(text ?? 'null')
  } catch {
    return DEFAULT_LOOK
  }
  const part = (name: string) =>
    typeof kept === 'object' && kept !== null ? (kept as Record<string, unknown>)[name] : undefined
  const theme = THEMES.find((t) => t === part('theme')) ?? DEFAULT_LOOK.theme
  const accent = ACCENTS.find((a) => a === part('accent')) ?? DEFAULT_LOOK.accent
  return { theme, accent }
}

/** `look` on `root`: `data-theme` for a named scheme, none for the computer's; `data-accent`. */
export function applyLook(root: HTMLElement, look: Look): void {
  if (look.theme === 'system') delete root.dataset.theme
  else root.dataset.theme = look.theme
  root.dataset.accent = look.accent
}
