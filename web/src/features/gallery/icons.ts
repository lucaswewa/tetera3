/**
 * The Gallery's own icons: Material Symbols, outlined at weight 300 as the registry's are
 * (ADR-0007), read by its `readSvg`. They are this feature's alone, so they are kept here, as the
 * live image's are (P1.20), not in `src/ui/icons.ts`, which a kickoff may move them to.
 *
 * A card type names its icon as a Material Symbol (ADR-0010). Nothing is fetched at run time, so
 * only the standard types' symbols are drawn as named; any other is drawn as a picture.
 */
import burstMode from '@material-symbols/svg-300/outlined/burst_mode.svg?raw'
import deleteIcon from '@material-symbols/svg-300/outlined/delete.svg?raw'
import download from '@material-symbols/svg-300/outlined/download.svg?raw'
import fitScreen from '@material-symbols/svg-300/outlined/fit_screen.svg?raw'
import fullscreen from '@material-symbols/svg-300/outlined/fullscreen.svg?raw'
import fullscreenExit from '@material-symbols/svg-300/outlined/fullscreen_exit.svg?raw'
import gridOn from '@material-symbols/svg-300/outlined/grid_on.svg?raw'
import gridView from '@material-symbols/svg-300/outlined/grid_view.svg?raw'
import image from '@material-symbols/svg-300/outlined/image.svg?raw'
import panorama from '@material-symbols/svg-300/outlined/panorama.svg?raw'
import pause from '@material-symbols/svg-300/outlined/pause.svg?raw'
import photoCamera from '@material-symbols/svg-300/outlined/photo_camera.svg?raw'
import playArrow from '@material-symbols/svg-300/outlined/play_arrow.svg?raw'
import refresh from '@material-symbols/svg-300/outlined/refresh.svg?raw'
import panelClose from '@material-symbols/svg-300/outlined/right_panel_close.svg?raw'
import panelOpen from '@material-symbols/svg-300/outlined/right_panel_open.svg?raw'
import stacks from '@material-symbols/svg-300/outlined/stacks.svg?raw'
import timelapse from '@material-symbols/svg-300/outlined/timelapse.svg?raw'
import viewAgenda from '@material-symbols/svg-300/outlined/view_agenda.svg?raw'
import wandStars from '@material-symbols/svg-300/outlined/wand_stars.svg?raw'
import zoomIn from '@material-symbols/svg-300/outlined/zoom_in.svg?raw'
import zoomOut from '@material-symbols/svg-300/outlined/zoom_out.svg?raw'
import { readSvg, type Drawing } from '../../ui/icons'

/** The icons, each by what its button does or what it shows. */
export const GALLERY_ICONS = {
  /** Show the cards as thumbnails only. */
  thumbnails: readSvg(gridView),
  /** Show the cards with their details. */
  details: readSvg(viewAgenda),
  refresh: readSvg(refresh),
  /** Show the sidebar, or hide it. */
  sidebarOpen: readSvg(panelOpen),
  sidebarClose: readSvg(panelClose),
  download: readSvg(download),
  delete: readSvg(deleteIcon),
  zoomIn: readSvg(zoomIn),
  zoomOut: readSvg(zoomOut),
  /** Show all of the picture. */
  fit: readSvg(fitScreen),
  /** Fill the screen with the viewer, or stop. */
  fullScreen: readSvg(fullscreen),
  leaveFullScreen: readSvg(fullscreenExit),
  play: readSvg(playArrow),
  pause: readSvg(pause),
  /** A dataset with no thumbnail, of a card type whose symbol isn't drawn here. */
  picture: readSvg(image),
} as const satisfies Readonly<Record<string, Drawing>>

/**
 * The symbols drawn as named: the standard card types' (ADR-0010), the stitched image's
 * (P4.04's `tetera.stitched`) and the bulk actions'. `auto_awesome` is drawn as its successor in
 * this release of the symbols, `wand_stars`.
 */
const SYMBOLS: Readonly<Record<string, Drawing>> = {
  photo_camera: readSvg(photoCamera),
  burst_mode: readSvg(burstMode),
  stacks: readSvg(stacks),
  grid_on: readSvg(gridOn),
  timelapse: readSvg(timelapse),
  auto_awesome: readSvg(wandStars),
  panorama: readSvg(panorama),
  delete: GALLERY_ICONS.delete,
  image: GALLERY_ICONS.picture,
}

/** Material Symbol `name` as drawn here: itself if it is one of `SYMBOLS`, else a picture. */
export function symbol(name: string): Drawing {
  return SYMBOLS[name] ?? GALLERY_ICONS.picture
}
