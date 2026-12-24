// The status indicator's own icon (P1.21): Material Symbols, outlined at weight 300 as the
// registry's are (ADR-0007), read by its `readSvg`. It is this feature's alone, so it is kept
// here, as the Gallery's and the live image's are, not in `src/ui/icons.ts`, which a kickoff may
// move it to. Healthy, Degraded and Fault are drawn with the registry's success, warning and
// failure.
import help from '@material-symbols/svg-300/outlined/help.svg?raw'
import { readSvg, type Drawing } from '../../ui/icons'

/** The icons, each by what it shows. */
export const STATUS_ICONS = {
  /** No status to show: a question mark in a circle. */
  unknown: readSvg(help),
} as const satisfies Readonly<Record<string, Drawing>>
