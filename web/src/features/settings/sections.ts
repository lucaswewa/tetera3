/**
 * The Settings tab's sections (P1.28), after microscope's `web/src/views/SettingsPage.vue`: listed
 * in the tab's pane in two groups, this browser's preferences and the microscope's settings, each
 * at `#/settings/<id>`. Without a section in the address, or with one it doesn't know, the tab
 * shows Display. Simulation is listed only while the service serves the `simulation` Thing, and
 * Extensions (P2.17) while it serves `extensions`. M3's two, Camera–stage mapping (P3.12) and
 * Calibration (P3.09), are always listed, each its phase's. Pure, so it is tested without a page.
 */

/** A section's id: the last part of its address, `#/settings/display`. */
export type SectionId =
  | 'display'
  | 'stage-control'
  | 'stage'
  | 'camera'
  | 'camera-stage-mapping'
  | 'calibration'
  | 'simulation'
  | 'extensions'
  | 'system'

/** Whose a section's settings are: this browser's own, or the microscope's, for every client. */
export type Keeper = 'browser' | 'microscope'

/** A section of the tab. */
export interface Section {
  readonly id: SectionId
  /** Its name, in the pane and as its heading. */
  readonly title: string
  readonly keeper: Keeper
  /** The Thing it needs the service to serve to be listed, if it needs one. */
  readonly needs?: string
}

/** A group of sections, under its heading in the pane. */
export interface Group {
  readonly keeper: Keeper
  readonly title: string
  /** What its sections keep, and for whom: said under each section's heading. */
  readonly said: string
  readonly sections: readonly Section[]
}

/** The groups, in the pane's order, and their sections in theirs. */
export const GROUPS: readonly Group[] = [
  {
    keeper: 'browser',
    title: 'This browser',
    said: 'Kept in this browser, for it alone.',
    sections: [
      { id: 'display', title: 'Display', keeper: 'browser' },
      { id: 'stage-control', title: 'Stage control', keeper: 'browser' },
    ],
  },
  {
    keeper: 'microscope',
    title: 'The microscope',
    said: 'Kept by the microscope, for everyone who uses it.',
    sections: [
      { id: 'stage', title: 'Stage', keeper: 'microscope' },
      { id: 'camera', title: 'Camera', keeper: 'microscope' },
      { id: 'camera-stage-mapping', title: 'Camera–stage mapping', keeper: 'microscope' },
      { id: 'calibration', title: 'Calibration', keeper: 'microscope' },
      { id: 'simulation', title: 'Simulation', keeper: 'microscope', needs: 'simulation' },
      { id: 'extensions', title: 'Extensions', keeper: 'microscope', needs: 'extensions' },
      { id: 'system', title: 'System', keeper: 'microscope' },
    ],
  },
]

/** Every section, in the pane's order. */
export const SECTIONS: readonly Section[] = GROUPS.flatMap((group) => group.sections)

/** The section shown without one in the address, or with one the tab doesn't know. */
export const FIRST: Section = SECTIONS[0]!

/**
 * The section the address names, `param` being its route's `section`: Display unless it names
 * one. One the service doesn't serve is still shown, and says so: its address may be followed
 * before the service's Things are known.
 */
export function sectionNamed(param: unknown): Section {
  return SECTIONS.find((section) => section.id === param) ?? FIRST
}

/**
 * The groups as the pane lists them, with `served` the Things the service serves, or undefined
 * until it is known: a section that needs a Thing is listed only once it is served. A group left
 * with no section isn't listed.
 */
export function listed(served: ReadonlySet<string> | undefined): Group[] {
  return GROUPS.map((group) => ({
    ...group,
    sections: group.sections.filter(
      (section) => section.needs === undefined || served?.has(section.needs) === true,
    ),
  })).filter((group) => group.sections.length > 0)
}

/** The group of `section`. */
export function groupOf(section: Section): Group {
  return GROUPS.find((group) => group.keeper === section.keeper)!
}
