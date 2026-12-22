// The icons the app uses (ADR-0007): Material Symbols, outlined, at weight 300, each imported
// from its package as its file's text, under the app's own name for it. Nothing is fetched at
// run time; a name not here fails the type check where `Icon` is given it.
import add from '@material-symbols/svg-300/outlined/add.svg?raw'
import arrowBack from '@material-symbols/svg-300/outlined/arrow_back.svg?raw'
import arrowDownward from '@material-symbols/svg-300/outlined/arrow_downward.svg?raw'
import arrowForward from '@material-symbols/svg-300/outlined/arrow_forward.svg?raw'
import arrowUpward from '@material-symbols/svg-300/outlined/arrow_upward.svg?raw'
import check from '@material-symbols/svg-300/outlined/check.svg?raw'
import checkCircle from '@material-symbols/svg-300/outlined/check_circle.svg?raw'
import close from '@material-symbols/svg-300/outlined/close.svg?raw'
import contrast from '@material-symbols/svg-300/outlined/contrast.svg?raw'
import darkMode from '@material-symbols/svg-300/outlined/dark_mode.svg?raw'
import error from '@material-symbols/svg-300/outlined/error.svg?raw'
import home from '@material-symbols/svg-300/outlined/home.svg?raw'
import doubleDown from '@material-symbols/svg-300/outlined/keyboard_double_arrow_down.svg?raw'
import doubleUp from '@material-symbols/svg-300/outlined/keyboard_double_arrow_up.svg?raw'
import info from '@material-symbols/svg-300/outlined/info.svg?raw'
import arrowDown from '@material-symbols/svg-300/outlined/keyboard_arrow_down.svg?raw'
import lightMode from '@material-symbols/svg-300/outlined/light_mode.svg?raw'
import remove from '@material-symbols/svg-300/outlined/remove.svg?raw'
import palette from '@material-symbols/svg-300/outlined/palette.svg?raw'
import warning from '@material-symbols/svg-300/outlined/warning.svg?raw'

/** An icon as drawn: its view box and its paths. */
export interface Drawing {
  readonly viewBox: string
  readonly paths: readonly string[]
}

/**
 * A file of the package read: one `<svg>` with a `viewBox`, holding only `<path d="…"/>`s.
 * Anything else is refused, so nothing in a file is drawn wrong or left out unnoticed.
 */
export function readSvg(text: string): Drawing {
  const svg = /^\s*<svg\b([^>]*)>([\s\S]*)<\/svg>\s*$/.exec(text)
  const viewBox = /\bviewBox="([-\d.\s]+)"/.exec(svg?.[1] ?? '')?.[1]
  if (svg === null || viewBox === undefined) throw new Error('an icon is one <svg> with a viewBox')
  const paths: string[] = []
  const rest = (svg[2] ?? '').replace(/<path d="([^"]+)"\s*\/>/g, (_, d: string) => {
    paths.push(d)
    return ''
  })
  if (rest.trim() !== '' || paths.length === 0) {
    throw new Error(`an icon holds only paths, not \`${rest.trim().slice(0, 40)}\``)
  }
  return { viewBox, paths }
}

const FILES = {
  'theme-light': lightMode,
  'theme-dark': darkMode,
  'theme-system': contrast,
  accent: palette,
  check,
  close,
  'chevron-down': arrowDown,
  // A notice's tone.
  info,
  success: checkCircle,
  warning,
  failure: error,
  // A number stepped, and the D-pad: x and y, z, and home.
  add,
  remove,
  left: arrowBack,
  right: arrowForward,
  up: arrowUpward,
  down: arrowDownward,
  'z-up': doubleUp,
  'z-down': doubleDown,
  home,
} as const

/** The app's names for its icons. */
export type IconName = keyof typeof FILES

/** Every icon, by the app's name. */
export const ICONS = Object.fromEntries(
  Object.entries(FILES).map(([name, text]) => [name, readSvg(text)]),
) as Readonly<Record<IconName, Drawing>>

/** The names, in the registry's order. */
export const ICON_NAMES = Object.keys(FILES) as IconName[]
