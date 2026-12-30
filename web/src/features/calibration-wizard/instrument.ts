/**
 * The calibrations as the app knows them (P3.09): each record read through the `settings`
 * Thing's `read`, and the instrument as it is now, the stage's capabilities and `axis_inverted`,
 * the camera's capabilities and mode, and when the service started; and from them, each task's
 * state. Read when the wizard asks, as it opens and after each run, and when Settings ›
 * Calibration is shown.
 *
 * **What the camera applied** (P1.17), its mode, format, binning and region with the rest, is
 * kept apart, as one value: read from its `config` with each reading, and kept from each
 * configuration its `configured` tells while the camera's state is shown, as the wizard is open
 * or Settings › Calibration shown. So a calibration made with the camera set up otherwise shows
 * as stale at once, wherever the camera was set. A reading begun before a `configured` was told
 * is older than it, and let go. Nothing is followed otherwise: each stream a page holds open
 * takes one of the six connections a browser makes to the service (ADR-0022).
 */
import { defineStore } from 'pinia'
import { computed, ref, shallowRef, watch } from 'vue'
import {
  consume,
  messageOf,
  useConnectionStore,
  useThingsStore,
  type Client,
  type Descriptions,
} from '../../api'
import { taskStates, type Instrument } from './needs'
import {
  OWNERS,
  RECORDS,
  cameraNowOf,
  parseRecord,
  stageIdOf,
  type Kept,
  type RecordName,
  type Records,
} from './records'

/** The camera's Thing. */
const CAMERA = 'camera'

/** The camera's property of the configuration it applied (P1.17). */
const CONFIG = 'config'

/** The camera's event telling each configuration it applies, whole: `config`'s value. */
const CONFIGURED = 'configured'

/** Every record missing. */
export const NO_RECORDS: Records = {
  stage: undefined,
  camera: undefined,
  background: undefined,
  mapping: undefined,
  sets: undefined,
}

/** What was read: the records, the instrument, and when the service started. */
export interface Read {
  readonly records: Records
  readonly stage: { readonly capabilities: unknown; readonly inverted: unknown }
  /** The camera's capabilities, and its mode, for a service that serves no `config`. */
  readonly camera: { readonly capabilities: unknown; readonly mode: unknown }
  readonly started: string | undefined
}

/** Property `name` of Thing `thing`, if the service serves both. */
async function property(
  client: Client,
  all: Descriptions,
  thing: string,
  name: string,
): Promise<unknown> {
  const td = all[thing]
  if (td?.properties?.[name] === undefined) return undefined
  return consume(client, thing, td).readProperty(name)
}

/** Every record, through the `settings` Thing, and the instrument as it is now. */
export async function readAll(client: Client, all: Descriptions): Promise<Read> {
  const td = all.settings
  const settings = td?.actions?.read === undefined ? undefined : consume(client, 'settings', td)
  const record = async <N extends RecordName>(name: N) => {
    if (settings === undefined) return undefined
    const kept = await settings.run<Kept | null>('read', { owner: OWNERS[name] })
    return parseRecord(name, kept)
  }
  const [read, capabilities, inverted, cameraCapabilities, mode, started] = await Promise.all([
    Promise.all(RECORDS.map((name) => record(name))),
    property(client, all, 'stage', 'capabilities'),
    property(client, all, 'stage', 'axis_inverted'),
    property(client, all, CAMERA, 'capabilities'),
    property(client, all, CAMERA, 'mode'),
    property(client, all, 'system', 'started'),
  ])
  const records = Object.fromEntries(RECORDS.map((name, n) => [name, read[n]])) as Records
  return {
    records,
    stage: { capabilities, inverted },
    camera: { capabilities: cameraCapabilities, mode },
    started: typeof started === 'string' ? started : undefined,
  }
}

/**
 * The instrument as `read` saw it, with the Things the service serves, and `config`, what the
 * camera applied as it last told it.
 */
export function instrumentOf(
  read: Read | undefined,
  served: ReadonlySet<string>,
  config?: unknown,
): Instrument {
  const inverted = read?.stage.inverted
  const z =
    typeof inverted === 'object' && inverted !== null && 'z' in inverted ? inverted.z : undefined
  return {
    served,
    stage: stageIdOf(read?.stage.capabilities),
    zInverted: typeof z === 'boolean' ? z : undefined,
    camera: cameraNowOf(read?.camera.capabilities, read?.camera.mode, config),
  }
}

/** The calibrations, as the wizard and Settings › Calibration read them. */
export const useCalibrationStore = defineStore('calibration-wizard', () => {
  const connection = useConnectionStore()
  const things = useThingsStore()
  const read = shallowRef<Read>()
  /** What the camera applied, as it last told it: none until read, nor where it serves none. */
  const config = shallowRef<unknown>()
  /** How many configurations the camera told: a reading begun before one is older than it. */
  let told = 0
  /** How many follow what the camera applies: while any do, its `configured` is listened to. */
  const following = ref(0)
  /** Why they couldn't be read, the last time they were. */
  const unread = ref<string>()
  /** Whether a reading is on its way. */
  const reading = ref(false)
  let asked = 0
  /** The latest reading asked for: whether it read them. */
  let latest: Promise<boolean> = Promise.resolve(false)

  const served = computed(() => new Set(Object.keys(connection.descriptions ?? {})))
  const records = computed(() => read.value?.records ?? NO_RECORDS)
  const instrument = computed(() => instrumentOf(read.value, served.value, config.value))
  const states = computed(() => taskStates(records.value, instrument.value))

  /** Reads what the camera applied: kept, unless the camera told a configuration meanwhile. */
  async function readConfig(client: Client, all: Descriptions): Promise<void> {
    const before = told
    const now = await property(client, all, CAMERA, CONFIG)
    if (told === before) config.value = now
  }

  // While followed, each configuration the camera tells is what it applied now.
  watch(
    () => (following.value > 0 ? things.thing(CAMERA) : undefined),
    (camera, _, onCleanup) => {
      if (camera === undefined) return
      onCleanup(
        camera.onEvent(CONFIGURED, ({ data }) => {
          told += 1
          config.value = data
        }),
      )
    },
    { immediate: true },
  )

  /**
   * Keeps what the camera applied as it is, until the answer is called: read now, unless a
   * reading on its way reads it with the rest, and each configuration its `configured` tells
   * after. The wizard follows it while it is open, and Settings › Calibration while it is shown.
   */
  function followConfig(): () => void {
    following.value += 1
    const all = connection.descriptions
    if (all !== undefined && !reading.value) {
      void readConfig(connection.client, all).catch(() => undefined)
    }
    let left = false
    return () => {
      if (left) return
      left = true
      following.value -= 1
    }
  }

  /**
   * Reads them again: whether they were read. A reading asked for after this one wins, and this
   * one answers as it does, once it has read them: whoever asked first decides on what was read
   * last.
   */
  function refresh(): Promise<boolean> {
    const all = connection.descriptions
    if (all === undefined) return Promise.resolve(false)
    asked += 1
    const mine = asked
    reading.value = true
    const reads = (async (): Promise<boolean> => {
      try {
        // What the camera applied, unread, leaves the camera judged by the rest.
        const camera = readConfig(connection.client, all).catch(() => undefined)
        const [now] = await Promise.all([readAll(connection.client, all), camera])
        if (mine !== asked) return await latest
        read.value = now
        unread.value = undefined
        return true
      } catch (error) {
        if (mine !== asked) return await latest
        unread.value = messageOf(error)
        return false
      } finally {
        if (mine === asked) reading.value = false
      }
    })()
    latest = reads
    return reads
  }

  return {
    read,
    unread,
    reading,
    records,
    config,
    instrument,
    states,
    /** When the service started, as its `system` Thing says: none if it doesn't. */
    started: computed(() => read.value?.started),
    refresh,
    followConfig,
  }
})
