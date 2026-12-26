/**
 * The packages as Settings › Extensions shows them (P2.17), after Tetera's
 * `web/src/features/extensions/extensions.ts`: each package installed, what its manifest says it
 * is and provides, what this start did with it and what the next will, whether that waits for a
 * restart, and what may be asked of it. The `extensions` Thing (P2.14) serves them: `installed`,
 * as the next start will find them; `plan`, what this start did; `pending`, those whose next start
 * differs; and `restart_needed`, why, in its words. Pure, so it is tested without a page.
 */
import type { ValueOf } from '../../api'

/** The extensions' Thing. */
export const EXTENSIONS = 'extensions'

/** A package installed, as the next start will find it. */
export type Installed = ValueOf<'extensions', 'installed'>[number]

/** A package in this start's load plan, and what came of it. */
export type Planned = ValueOf<'extensions', 'plan'>[number]

/** A package whose next start differs from this one's. */
export type Pending = ValueOf<'extensions', 'pending'>[number]

/** Why the next start differs from this one, for a package, in the server's words. */
export type RestartReason = ValueOf<'extensions', 'restart_needed'>[number]

/** Where a package is uploaded, and the most bytes it may hold. */
export type Upload = NonNullable<ValueOf<'extensions', 'upload'>>

/** What a package's manifest says. */
export type Manifest = NonNullable<Installed['manifest']>

/** Who an extension is, and what it provides and asks for: its manifest's `[extension]`. */
export type About = Manifest['extension']

/** What a start does with a package. */
export type Does = Planned['does']

/** What an extension may ask the host for. */
export type Permission = About['permissions'][number]

/**
 * How often the packages are read, in ms: none of their properties is observed, and each is read
 * again at once after a change or an upload.
 */
export const EVERY = 5_000

/** A package's file, as a person chooses it: a ZIP named `.tetx` (ADR-0028). */
export const PACKAGE = '.tetx'

/** What an extension provides, in the section's order, each kind with its name. */
export const PROVIDES = [
  ['devices', 'Devices'],
  ['nodes', 'Nodes'],
  ['workflows', 'Workflows'],
  ['panels', 'Panels'],
  ['card_types', 'Card types'],
] as const satisfies readonly (readonly [keyof About['provides'], string])[]

/** A kind of thing an extension provides. */
export type Provides = (typeof PROVIDES)[number][0]

/** What each permission lends, in words. */
export const PERMISSIONS: Readonly<Record<Permission, string>> = {
  gpu: 'The GPU',
  instrument: 'The instrument',
}

/** The kinds of code a package holds, as its manifest names them. */
export type Kind = 'rust' | 'python'

/** Each kind, in words. */
export const KINDS: Readonly<Record<Kind, string>> = {
  rust: 'Rust library',
  python: 'Python module',
}

/** What may be asked of a package: enabled, disabled, removed, or its removal withdrawn. */
export type Change = 'enable' | 'disable' | 'remove' | 'keep'

/** The action each change asks for: *Keep* is `enable`, which withdraws a removal. */
export const ACTIONS = {
  enable: 'enable',
  disable: 'disable',
  remove: 'remove',
  keep: 'enable',
} as const satisfies Record<Change, 'enable' | 'disable' | 'remove'>

/** Each change's button. */
export const CHANGE_LABELS: Readonly<Record<Change, string>> = {
  enable: 'Enable',
  disable: 'Disable',
  remove: 'Remove',
  keep: 'Keep',
}

/** What a start does, or did, with a package: its version, and the guard and why if it says. */
export interface Start {
  readonly version: string
  readonly does: Does
  readonly guard: string | undefined
  readonly why: string | undefined
}

/** A package as the section shows it. */
export interface Row {
  readonly id: string
  /** Its name, or its ID when its manifest isn't known. */
  readonly name: string
  /** The version installed: the one the next start loads, empty if its state can't be read. */
  readonly version: string
  readonly publisher: string | undefined
  readonly license: string | undefined
  readonly kind: Kind | undefined
  readonly description: string | undefined
  /** What it provides, each kind with any, in `PROVIDES`'s order. */
  readonly provides: readonly { readonly kind: Provides; readonly names: readonly string[] }[]
  /** What it asks the host for. */
  readonly permissions: readonly Permission[]
  /** What this start did with it: none for one installed since. */
  readonly now: Start | undefined
  /** What the next start will do with it. */
  readonly next: Start
  /** Whether the next start differs from this one, as the server says: a change waiting. */
  readonly waits: boolean
  /** What may be asked of it, in the section's order. */
  readonly changes: readonly Change[]
}

/**
 * What may be asked of a package in `state`: its removal withdrawn, once asked; else enabled or
 * disabled, and removed. One whose state can't be read may only be removed.
 */
export function changesOf(state: Installed['state']): Change[] {
  if (state === null || state === undefined) return ['remove']
  if (state.remove) return ['keep']
  return [state.enabled ? 'disable' : 'enable', 'remove']
}

/** The kind of code `manifest` names: a Rust library or a Python module, if it names one. */
export function kindOf(manifest: Manifest | null | undefined): Kind | undefined {
  if (manifest?.rust !== null && manifest?.rust !== undefined) return 'rust'
  if (manifest?.python !== null && manifest?.python !== undefined) return 'python'
  return undefined
}

/** Text the server gave, or none for an empty one. */
const given = (text: string | null | undefined): string | undefined =>
  text === null || text === undefined || text === '' ? undefined : text

/** A start, its guard and why only if it says them. */
function startOf(start: {
  version: string
  does: Does
  guard?: string | null
  why?: string | null
}): Start {
  return {
    version: start.version,
    does: start.does,
    guard: given(start.guard),
    why: given(start.why),
  }
}

/**
 * The section's rows: each package installed, by its name, then its ID, with what `plan`, this
 * start's, did with it, and whether it is `pending`. One whose manifest isn't read, as one asked
 * to be removed isn't, is as `known` last had it.
 */
export function rowsOf(
  installed: readonly Installed[],
  plan: readonly Planned[],
  pending: readonly Pending[],
  known: ReadonlyMap<string, Manifest> = new Map(),
): Row[] {
  return installed
    .map((one): Row => {
      const manifest = one.manifest ?? known.get(one.id)
      const about = manifest?.extension
      const planned = plan.find((each) => each.id === one.id)
      return {
        id: one.id,
        name: given(about?.name) ?? one.id,
        version: one.state?.version ?? one.next.version,
        publisher: given(about?.publisher),
        license: given(about?.license),
        kind: kindOf(manifest),
        description: given(about?.description),
        provides: PROVIDES.map(([kind]) => ({ kind, names: about?.provides[kind] ?? [] })).filter(
          (each) => each.names.length > 0,
        ),
        permissions: about?.permissions ?? [],
        now: planned === undefined ? undefined : startOf(planned),
        next: startOf(one.next),
        waits: pending.some((each) => each.id === one.id),
        changes: changesOf(one.state),
      }
    })
    .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id))
}

/** What this start did with a package, in words. */
const DID: Readonly<Record<Does, string>> = {
  load: 'Loaded',
  disabled: 'Disabled',
  removed: 'Removed',
  refused: 'Refused',
  failed: 'Failed to load',
}

/** What the next start will do with a package, in words. */
const WILL: Readonly<Record<Does, string>> = {
  load: 'Loads it',
  disabled: 'Leaves it disabled',
  removed: 'Removes it',
  refused: 'Refuses it',
  failed: 'Fails to load it',
}

/**
 * What a start did with `row`, `when` it is this one, or will do, the next: in words, with its
 * version if it isn't the one installed, the guard that refused it, and why. None is said of this
 * start for a package installed since.
 */
export function startSaid(start: Start | undefined, row: Row, when: 'now' | 'next'): string {
  if (start === undefined) return 'Not installed yet'
  const does = (when === 'now' ? DID : WILL)[start.does]
  const by = start.guard === undefined ? does : `${does} by its ${start.guard} guard`
  const words =
    start.version === row.version || start.version === '' ? by : `${by}, version ${start.version}`
  return start.why === undefined ? words : `${words}: ${start.why}`
}

/** Who made `row`, under what licence, and its kind, as far as its manifest says. */
export function bySaid(row: Row): string {
  return [row.publisher, row.license, row.kind === undefined ? undefined : KINDS[row.kind]]
    .filter((one): one is string => one !== undefined)
    .join(' · ')
}
