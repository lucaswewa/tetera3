/**
 * The accents as Display offers them (P1.28), after microscope's `web/src/theme/accents.ts`: P0.03's
 * nine (`src/theme/theme.ts`, ADR-0007), each by the name of its colour, in microscope's three
 * groups. The colours are the tokens' own: a swatch names its accent, `data-accent`, and is filled
 * with `--accent-fill`, as tokens.css lets any element show an accent other than the app's.
 */
import { ACCENTS, DEFAULT_LOOK, type Accent } from '../../theme/theme'

/** An accent as Display offers it. */
export interface AccentChoice {
  readonly id: Accent
  /** Its colour's name, as microscope's Settings had it. */
  readonly label: string
}

/** A group of accents, under its name. */
export interface AccentGroup {
  readonly title: string
  readonly accents: readonly AccentChoice[]
}

/** Each accent's colour's name. */
export const ACCENT_LABELS: Readonly<Record<Accent, string>> = {
  magenta: 'Magenta',
  amaranth: 'Amaranth purple',
  violet: 'Chinese violet',
  fern: 'Fern green',
  mantis: 'Mantis',
  hunter: 'Hunter green',
  midnight: 'Midnight blue',
  dusk: 'Dusk blue',
  harbor: 'Harbor blue',
}

/** The accents in their groups, as Display lists them: each of the nine once. */
export const ACCENT_GROUPS: readonly AccentGroup[] = [
  { title: 'Magentas', ids: ['magenta', 'amaranth', 'violet'] },
  { title: 'Greens', ids: ['fern', 'mantis', 'hunter'] },
  { title: 'Blues', ids: ['midnight', 'dusk', 'harbor'] },
].map(({ title, ids }) => ({
  title,
  accents: ids.map((id) => ({ id: id as Accent, label: labelOf(id as Accent) })),
}))

/** An accent's name as Display shows it: the default's says so. */
export function labelOf(accent: Accent): string {
  const label = ACCENT_LABELS[accent]
  return accent === DEFAULT_LOOK.accent ? `${label} (default)` : label
}

/** Whether `value` is one of the accents. */
export function isAccent(value: unknown): value is Accent {
  return (ACCENTS as readonly unknown[]).includes(value)
}
