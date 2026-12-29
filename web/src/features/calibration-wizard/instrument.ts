/**
 * The calibrations as the app knows them (P3.09): each record read through the `settings`
 * Thing's `read`, and the instrument as it is now, the stage's capabilities and `axis_inverted`,
 * the camera's capabilities, mode and configuration, and when the service started; and from them, each task's
 * state. Read when the wizard asks, as it opens and after each run, and when Settings ›
 * Calibration is shown: nothing is followed meanwhile.
 */
import { defineStore } from 'pinia'
import { computed, ref, shallowRef } from 'vue'
import { consume, messageOf, useConnectionStore, type Client, type Descriptions } from '../../api'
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
  readonly camera: {
    readonly capabilities: unknown
    readonly mode: unknown
    /** The configuration it applied (P1.17), where the service serves it. */
    readonly config: unknown
  }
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
  const [read, capabilities, inverted, cameraCapabilities, mode, config, started] =
    await Promise.all([
      Promise.all(RECORDS.map((name) => record(name))),
      property(client, all, 'stage', 'capabilities'),
      property(client, all, 'stage', 'axis_inverted'),
      property(client, all, 'camera', 'capabilities'),
      property(client, all, 'camera', 'mode'),
      property(client, all, 'camera', 'config'),
      property(client, all, 'system', 'started'),
    ])
  const records = Object.fromEntries(RECORDS.map((name, n) => [name, read[n]])) as Records
  return {
    records,
    stage: { capabilities, inverted },
    camera: { capabilities: cameraCapabilities, mode, config },
    started: typeof started === 'string' ? started : undefined,
  }
}

/** The instrument as `read` saw it, with the Things the service serves. */
export function instrumentOf(read: Read | undefined, served: ReadonlySet<string>): Instrument {
  const inverted = read?.stage.inverted
  const z =
    typeof inverted === 'object' && inverted !== null && 'z' in inverted ? inverted.z : undefined
  return {
    served,
    stage: stageIdOf(read?.stage.capabilities),
    zInverted: typeof z === 'boolean' ? z : undefined,
    camera: cameraNowOf(read?.camera.capabilities, read?.camera.mode, read?.camera.config),
  }
}

/** The calibrations, as the wizard and Settings › Calibration read them. */
export const useCalibrationStore = defineStore('calibration-wizard', () => {
  const connection = useConnectionStore()
  const read = shallowRef<Read>()
  /** Why they couldn't be read, the last time they were. */
  const unread = ref<string>()
  /** Whether a reading is on its way. */
  const reading = ref(false)
  let asked = 0
  /** The latest reading asked for: whether it read them. */
  let latest: Promise<boolean> = Promise.resolve(false)

  const served = computed(() => new Set(Object.keys(connection.descriptions ?? {})))
  const records = computed(() => read.value?.records ?? NO_RECORDS)
  const instrument = computed(() => instrumentOf(read.value, served.value))
  const states = computed(() => taskStates(records.value, instrument.value))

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
        const now = await readAll(connection.client, all)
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
    instrument,
    states,
    /** When the service started, as its `system` Thing says: none if it doesn't. */
    started: computed(() => read.value?.started),
    refresh,
  }
})
