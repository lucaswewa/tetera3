/**
 * Double-click to move (P3.10), after microscope's `web/src/control/clickToMove.ts`: a point of
 * the live image brought to its middle through the camera–stage mapping (ADR-0041, 16), by the
 * stage's `move_relative`. The record is read from the settings store as the point is
 * double-clicked, and the camera as it is set then (`setup.ts`). Without a record, or with one
 * that is stale or can't be read or used, the stage doesn't move: the tab says why, and offers
 * the calibration wizard's mapping. A move that fails is said too. While a move runs, further
 * double-clicks are let be: the move lock.
 */
import { computed, shallowRef, watch, type ShallowRef } from 'vue'
import { ApiError, messageOf, useThing, useThingsStore } from '../../api'
import { openWizard } from '../calibration-wizard'
import type { Point } from '../live-image'
import { MAPPING_OWNER, mappingOf, staleness, toMiddle, type Kept, type Stale } from './mapping'
import { setupNow, type Camera, type Configured } from './setup'

/** Why a double-click didn't move the stage, as the tab says it. */
export interface Unmoved {
  readonly title: string
  readonly message: string
  /** Whether measuring the mapping, in the calibration wizard, is the way on. */
  readonly measure: boolean
}

/** Why each part of the camera set up otherwise makes the record stale, in words. */
const STALE: Readonly<Record<Stale, string>> = {
  camera: 'It was measured with another camera.',
  mode: 'It was measured in another of the camera’s modes.',
  format: 'It was measured in another pixel format.',
  objective: 'It was measured through another objective.',
}

const AGAIN = 'Measure it again to move the stage by double-clicking.'

/** What a double-click says where the mapping can't move the stage. */
export const UNMOVED = {
  missing: {
    title: 'The camera–stage mapping isn’t measured',
    message: 'Double-clicking the image moves the stage by it: measure it first.',
    measure: true,
  },
  unreadable: {
    title: 'The camera–stage mapping can’t be read',
    message: `What is kept isn’t a mapping this app reads. ${AGAIN}`,
    measure: true,
  },
  unusable: {
    title: 'The camera–stage mapping can’t move the stage',
    message: `What it measured doesn’t make a move. ${AGAIN}`,
    measure: true,
  },
} as const satisfies Record<string, Unmoved>

/** What a double-click says where the record is stale, for `why`. */
export function staleSaid(why: Stale): Unmoved {
  return {
    title: 'The camera–stage mapping is stale',
    message: `${STALE[why]} ${AGAIN}`,
    measure: true,
  }
}

/** The double-click's move: what moves the stage to a point, and what it last said. */
export interface ClickToMove {
  /** Brings `point`, as the live image gives it, to the middle: unless a move runs already. */
  readonly moveTo: (point: Point) => Promise<void>
  /** Why the last double-click didn't move the stage, until the next, or until dismissed. */
  readonly unmoved: Readonly<ShallowRef<Unmoved | undefined>>
  /** Forgets what it said. */
  readonly dismiss: () => void
  /** Opens the calibration wizard on the mapping, and forgets what it said. */
  readonly measure: () => void
}

/** The objective in place, by its name, as the `objective` Thing's `current` gives it. */
function nameOf(current: unknown): string | null {
  if (typeof current !== 'object' || current === null) return null
  const name: unknown = (current as { name?: unknown }).name
  return typeof name === 'string' ? name : null
}

/** The double-click's move, for as long as the calling component is shown. */
export function useClickToMove(): ClickToMove {
  const settings = useThing('settings')
  const camera = useThing('camera')
  const stage = useThing('stage')
  const things = useThingsStore()
  const unmoved = shallowRef<Unmoved>()
  let moving = false

  // The camera's configuration, as it last told it while the tab is shown.
  const configured = shallowRef<Configured>()
  const liveCamera = computed(() => things.thing('camera'))
  watch(
    liveCamera,
    (found, _, onCleanup) => {
      if (found === undefined) return
      onCleanup(
        found.onEvent('configured', (event) => (configured.value = configuredOf(event.data))),
      )
    },
    { immediate: true },
  )

  /** The objective in place: none where the microscope has no turret, or doesn't know. */
  async function objective(): Promise<string | null> {
    const turret = things.thing('objective')
    if (turret === undefined || !turret.readable('current')) return null
    await turret.read('current')
    return nameOf(turret.properties.current?.value)
  }

  /** Why the stage can't move to `point`, or the move that brings it to the middle. */
  async function planned(point: Point): Promise<Unmoved | { x: number; y: number }> {
    const store = settings.value
    const found = camera.value
    if (store === undefined || found === undefined) {
      return {
        title: 'The stage didn’t move',
        message: 'This microscope has no camera, or doesn’t keep calibrations.',
        measure: false,
      }
    }
    const kept = (await store.run('read', { owner: MAPPING_OWNER })) as Kept | null
    const record = mappingOf(kept)
    if (record === undefined) return UNMOVED.missing
    if (record === 'unreadable') return UNMOVED.unreadable
    const [capabilities, mode, turret] = await Promise.all([
      found.read('capabilities'),
      found.read('mode'),
      objective(),
    ])
    const described: Camera = capabilities
    const now = setupNow(described, mode, configured.value, turret, record.setup)
    if (now === undefined) return UNMOVED.unusable
    const why = staleness(record.setup, now)
    if (why !== undefined) return staleSaid(why)
    return toMiddle(record, now, point) ?? UNMOVED.unusable
  }

  async function moveTo(point: Point): Promise<void> {
    if (moving) return
    moving = true
    unmoved.value = undefined
    try {
      const plan = await planned(point)
      if ('title' in plan) {
        unmoved.value = plan
        return
      }
      await stage.value?.run('move_relative', { x: plan.x, y: plan.y, z: 0 })
    } catch (error) {
      const busy = error instanceof ApiError && error.kind === 'busy'
      unmoved.value = {
        title: busy ? 'The microscope is busy' : 'The stage didn’t move',
        message: messageOf(error),
        measure: false,
      }
    } finally {
      moving = false
    }
  }

  return {
    moveTo,
    unmoved,
    dismiss: () => (unmoved.value = undefined),
    measure: () => {
      unmoved.value = undefined
      openWizard(['mapping'])
    },
  }
}

/** A `configured` event's data, as far as a setup reads it; undefined where it isn't one. */
export function configuredOf(data: unknown): Configured | undefined {
  if (typeof data !== 'object' || data === null) return undefined
  const { mode, format, binning, roi } = data as Record<string, unknown>
  const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null
  if (typeof mode !== 'number' || !isObject(format) || typeof format.kind !== 'string') {
    return undefined
  }
  if (!isObject(binning) || typeof binning.x !== 'number' || typeof binning.y !== 'number') {
    return undefined
  }
  const region = isObject(roi) ? (roi as unknown as Configured['roi']) : null
  return {
    mode,
    format: format as Configured['format'],
    binning: { x: binning.x, y: binning.y },
    roi: region,
  }
}
