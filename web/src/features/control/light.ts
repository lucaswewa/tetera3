/**
 * The light's part of the Control tab (P1.26): the `illumination` Thing as P1.17 serves it, in
 * what the tab reads of it. Its LED is its first channel: `led_on` says whether it is on, `light`
 * how each channel is set, and `capabilities` whether the LED dims. The service's document, which
 * the app's types are generated from, is the simulated configuration's, which has no light, so it
 * types none of it: these types are the Thing's own.
 */

/** The light's Thing. */
export const LIGHT = 'illumination'

/** How a channel is set, as `light` lists it. */
export interface ChannelLight {
  readonly channel: string
  readonly on: boolean
  /** From 0 to 1 of its fullest; kept while it is off. */
  readonly level: number
}

/** One of the light's channels, as its capabilities list it. */
export interface LightChannel {
  readonly name: string
  /** Whether its level is set between 0 and 1; if not, it is 0 or 1. */
  readonly dimmable: boolean
}

/** What `set_led` takes: on or off, and the level if it is to change. */
export interface SetLed {
  readonly led_on: boolean
  readonly level?: number
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** The LED's channel, the first, as `capabilities` lists it; none if it can't be read. */
export function ledChannel(capabilities: unknown): LightChannel | undefined {
  if (!isRecord(capabilities) || !Array.isArray(capabilities.channels)) return undefined
  const first: unknown = capabilities.channels[0]
  if (!isRecord(first) || typeof first.name !== 'string') return undefined
  return { name: first.name, dimmable: first.dimmable === true }
}

/** How the channel `name` is set, as `light` lists it; none if it can't be read. */
export function channelLight(light: unknown, name: string): ChannelLight | undefined {
  if (!Array.isArray(light)) return undefined
  const found: unknown = light.find((one: unknown) => isRecord(one) && one.channel === name)
  if (!isRecord(found) || typeof found.on !== 'boolean' || typeof found.level !== 'number') {
    return undefined
  }
  return { channel: name, on: found.on, level: found.level }
}
