// The Logging tab's own icons (P1.21): Material Symbols, outlined at weight 300 as the registry's
// are (ADR-0007), read by its `readSvg`. It is this feature's alone, so it is kept here, as the
// Gallery's and the live image's are, not in `src/ui/icons.ts`, which a kickoff may move it to.
import download from '@material-symbols/svg-300/outlined/download.svg?raw'
import { readSvg, type Drawing } from '../../ui/icons'

/** The icons, each by what it shows. */
export const LOG_ICONS = {
  /** A file to download: an arrow down to a line. */
  download: readSvg(download),
} as const satisfies Readonly<Record<string, Drawing>>
