/**
 * The live image's own icons: Material Symbols, outlined at weight 300 as the registry's are
 * (ADR-0007), read by its `readSvg`. They are this feature's alone, so they are kept here, as the
 * rail's are in `src/app/tabs.ts`, not in `src/ui/icons.ts`, which a kickoff may move them to.
 */
import fitScreen from '@material-symbols/svg-300/outlined/fit_screen.svg?raw'
import visibility from '@material-symbols/svg-300/outlined/visibility.svg?raw'
import visibilityOff from '@material-symbols/svg-300/outlined/visibility_off.svg?raw'
import zoomOutMap from '@material-symbols/svg-300/outlined/zoom_out_map.svg?raw'
import { readSvg, type Drawing } from '../../ui/icons'

/** The icons, each by what its button does. */
export const LIVE_ICONS = {
  /** Fit the image in its box. */
  fit: readSvg(fitScreen),
  /** Fill the box with the image. */
  fill: readSvg(zoomOutMap),
  /** Turn the stream on. */
  on: readSvg(visibility),
  /** Turn the stream off. */
  off: readSvg(visibilityOff),
} as const satisfies Readonly<Record<string, Drawing>>
