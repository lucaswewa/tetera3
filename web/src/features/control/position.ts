/**
 * The stage's position as the Control tab reads and shows it (P1.26): µm along x, y and z, in
 * the stage's frame (P1.17), to a tenth of a micrometre.
 */
import type { ValueOf } from '../../api'
import type { Axis } from './preferences'

/** Where the stage is, µm. */
export type Position = ValueOf<'stage', 'position'>

/** What the stage is doing. */
export type StageState = ValueOf<'stage', 'state'>

/** Whether `value` is a position: a finite number of µm along each axis. */
export function isPosition(value: unknown): value is Position {
  if (typeof value !== 'object' || value === null) return false
  const axes = value as Partial<Record<Axis, unknown>>
  return [axes.x, axes.y, axes.z].every((um) => typeof um === 'number' && Number.isFinite(um))
}

/** `um` as the tab shows it: to a tenth, with a minus sign, and never −0.0. */
export function formatUm(um: number): string {
  const text = um.toFixed(1)
  return /^-0\.0$/.test(text) ? '0.0' : text.replace('-', '\u2212')
}

/**
 * What the status line says the stage is doing: nothing once it is still, and `jogging` is
 * false, no press held and no jog on its way.
 */
export function doing(state: StageState | undefined, jogging: boolean): string {
  if (state === 'homing') return 'Homing…'
  if (jogging || state === 'moving' || state === 'jogging') return 'Moving…'
  return ''
}
