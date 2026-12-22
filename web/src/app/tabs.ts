// The rail's tabs (P1.11, plan Q12): OpenFlexure's, as microscope had them, and Workspace; the
// working tabs at the top, the instrument's own below. Each is reached at `#/<id>`, and shows its
// view from `src/views`, which its feature's phase replaces. Their icons are Material Symbols,
// outlined at weight 300 as the registry's are (ADR-0007), read by its `readSvg`. They are the
// rail's alone, so they are kept here, not in `src/ui/icons.ts`, which a kickoff may move them to.
import about from '@material-symbols/svg-300/outlined/info.svg?raw'
import control from '@material-symbols/svg-300/outlined/control_camera.svg?raw'
import gallery from '@material-symbols/svg-300/outlined/photo_library.svg?raw'
import slideScan from '@material-symbols/svg-300/outlined/grid_on.svg?raw'
import logging from '@material-symbols/svg-300/outlined/receipt_long.svg?raw'
import power from '@material-symbols/svg-300/outlined/power_settings_new.svg?raw'
import settings from '@material-symbols/svg-300/outlined/settings.svg?raw'
import sequence from '@material-symbols/svg-300/outlined/timelapse.svg?raw'
import view from '@material-symbols/svg-300/outlined/visibility.svg?raw'
import workspace from '@material-symbols/svg-300/outlined/analytics.svg?raw'
import { readSvg, type Drawing } from '../ui/icons'

/** The tabs' ids, in the rail's order, which Shift+↑ and Shift+↓ follow. */
export const TAB_IDS = [
  'view',
  'control',
  'slide-scan',
  'sequence',
  'gallery',
  'workspace',
  'settings',
  'logging',
  'about',
  'power',
] as const

/** A tab's id: its route's name, and its path, `#/<id>`. */
export type TabId = (typeof TAB_IDS)[number]

/** A tab of the rail. */
export interface Tab {
  readonly id: TabId
  /** Its name, under its icon in the rail, and in the window's title. */
  readonly label: string
  readonly icon: Drawing
  /** Its group: the working tabs at the top of the rail, the instrument's own below them. */
  readonly group: 'top' | 'bottom'
}

const tab = (id: TabId, label: string, icon: string, group: Tab['group']): Tab => ({
  id,
  label,
  icon: readSvg(icon),
  group,
})

/** The tabs, in the rail's order. */
export const TABS: readonly Tab[] = [
  tab('view', 'View', view, 'top'),
  tab('control', 'Control', control, 'top'),
  tab('slide-scan', 'Slide Scan', slideScan, 'top'),
  tab('sequence', 'Sequence', sequence, 'top'),
  tab('gallery', 'Gallery', gallery, 'top'),
  tab('workspace', 'Workspace', workspace, 'top'),
  tab('settings', 'Settings', settings, 'bottom'),
  tab('logging', 'Logging', logging, 'bottom'),
  tab('about', 'About', about, 'bottom'),
  tab('power', 'Power', power, 'bottom'),
]

/** The tab whose id is `name`, a route's name, if one is. */
export function tabNamed(name: unknown): Tab | undefined {
  return TABS.find((tab) => tab.id === name)
}
