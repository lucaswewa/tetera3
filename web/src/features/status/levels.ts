// The instrument's health as the app shows it (P1.21), after Tetera's
// `web/src/features/status/levels.ts`: the `status` Thing's status, as P1.18 rolls it up, taken as
// it is and never weighed again here; Unknown when there is none to show. Each level has an icon
// and a word, never its colour alone, and a change from one known level to another is said once.
// Pure, so it is tested without a page.
//
// P2.16 added the host's checks, the data root's disk, the memory and the GPU, and the extensions'
// health, which the service rolls into the instrument's level (P2.18): why it is at its level
// names them as it names the devices.
import type { ValueOf } from '../../api'
import { ICONS, type Drawing } from '../../ui/icons'
import { STATUS_ICONS } from './icons'

/** The instrument's status, as the `status` Thing's `status` says it. */
export type Status = ValueOf<'status', 'status'>

/** A device's health, within it. */
export type DeviceHealth = Status['devices'][number]

/** A job running or waiting, within it. */
export type JobSummary = Status['jobs'][number]

/** Who holds the instrument's lock, and who waits for it. */
export type LockStatus = Status['lock']

/** One of the host's checks, within it: the data root's disk, the memory, or the GPU. */
export type HostCheck = NonNullable<Status['host']>[number]

/** What a check of the host is of. */
export type Check = HostCheck['check']

/** The extensions' health, within it. */
export type ExtensionsHealth = NonNullable<Status['extensions']>

/** A level the service says: the instrument's, a device's, a check's or the extensions'. */
export type Level = Status['level']

/** A level as the app shows it: the service's, or Unknown without one. */
export type Shown = Level | 'unknown'

/** The levels the service says, from the best to the worst. */
export const LEVELS = ['healthy', 'degraded', 'fault'] as const satisfies readonly Level[]

/** A device's role, as the status names it. */
export type Role = DeviceHealth['role']

/** Each level's look: its icon, the token of the icon's colour, and its word. */
export interface Look {
  readonly drawing: Drawing
  readonly colour: string
  readonly word: string
}

export const LOOKS: Readonly<Record<Shown, Look>> = {
  healthy: { drawing: ICONS.success, colour: 'var(--success)', word: 'Healthy' },
  degraded: { drawing: ICONS.warning, colour: 'var(--warning)', word: 'Degraded' },
  fault: { drawing: ICONS.failure, colour: 'var(--danger)', word: 'Fault' },
  unknown: { drawing: STATUS_ICONS.unknown, colour: 'var(--text-muted)', word: 'Unknown' },
}

/** Each role's name, for people. */
export const ROLES: Readonly<Record<Role, string>> = {
  stage: 'Stage',
  objective: 'Objective',
  illumination: 'Illumination',
  camera: 'Camera',
}

/** Each check's name, for people. */
export const CHECKS: Readonly<Record<Check, string>> = {
  disk: 'Disk',
  memory: 'Memory',
  gpu: 'GPU',
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isLevel = (value: unknown): value is Level =>
  typeof value === 'string' && (LEVELS as readonly string[]).includes(value)

const reasoned = (one: Record<string, unknown>) =>
  isLevel(one.level) &&
  Array.isArray(one.reasons) &&
  one.reasons.every((reason) => typeof reason === 'string')

/**
 * `value` read as a status, as far as the app shows it: its level, each device's level and
 * reasons; the host's checks, each with its reading, or why the host isn't read; the extensions'
 * health; its jobs and its lock. Undefined for anything not of that shape.
 */
export function readStatus(value: unknown): Status | undefined {
  if (!isRecord(value) || !isLevel(value.level) || typeof value.at !== 'string') return undefined
  const { devices, jobs, lock, host, host_unread: unread, extensions } = value
  if (!Array.isArray(devices) || !Array.isArray(jobs) || !isRecord(lock)) return undefined
  const deviceShaped = (one: unknown) =>
    isRecord(one) && typeof one.role === 'string' && reasoned(one)
  if (!devices.every(deviceShaped)) return undefined
  const checkShaped = (one: unknown) =>
    isRecord(one) &&
    typeof one.check === 'string' &&
    typeof one.reading === 'string' &&
    reasoned(one)
  if (host !== undefined && !(Array.isArray(host) && host.every(checkShaped))) return undefined
  if (unread != null && typeof unread !== 'string') return undefined
  if (
    extensions != null &&
    !(isRecord(extensions) && typeof extensions.loaded === 'number' && reasoned(extensions))
  ) {
    return undefined
  }
  const jobShaped = (one: unknown) => isRecord(one) && typeof one.title === 'string'
  if (!jobs.every(jobShaped)) return undefined
  if (lock.waiting !== undefined && !Array.isArray(lock.waiting)) return undefined
  return value as Status
}

/**
 * Why the instrument is at its level: each device at it, each of the host's checks, and the
 * extensions, with their reasons.
 */
export function why(status: Status): string {
  const at = (one: { level: Level; reasons: readonly string[] }) =>
    one.level === status.level && one.reasons.length > 0
  return [
    ...status.devices.filter(at).map((one) => [ROLES[one.role] ?? one.role, one.reasons] as const),
    ...(status.host ?? [])
      .filter(at)
      .map((one) => [CHECKS[one.check] ?? one.check, one.reasons] as const),
    ...(status.extensions != null && at(status.extensions)
      ? [['Extensions', status.extensions.reasons] as const]
      : []),
  ]
    .map(([name, reasons]) => `${name}: ${reasons.join('; ')}`)
    .join('. ')
}

/**
 * What the change from `before`, the last level known, to `now` says, as a sentence: nothing for
 * the first level known, nor for the same level again.
 */
export function said(before: Level | undefined, now: Status): string | undefined {
  if (before === undefined || before === now.level) return undefined
  const reasons = why(now)
  switch (now.level) {
    case 'healthy':
      return 'The microscope is healthy again.'
    case 'degraded':
      return reasons === ''
        ? 'The microscope is degraded.'
        : `The microscope is degraded. ${reasons}.`
    case 'fault':
      return reasons === ''
        ? 'The microscope has a fault.'
        : `The microscope has a fault. ${reasons}.`
  }
}

/** A moment in RFC 3339, as the reader's clock shows it, or as given if it isn't one. */
export function clockTime(moment: string, options: { timeZone?: string } = {}): string {
  const date = new Date(moment)
  if (Number.isNaN(date.getTime())) return moment
  return new Intl.DateTimeFormat(undefined, {
    dateStyle: 'medium',
    timeStyle: 'medium',
    timeZone: options.timeZone,
  }).format(date)
}
