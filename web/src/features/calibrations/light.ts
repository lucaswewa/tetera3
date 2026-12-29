/**
 * The light, as the darks need it off (P3.06): the `illumination` Thing as P1.17 serves it, in
 * what the camera's parts read of it. `light` says how each channel is set, and `set_led`
 * switches the LED, its first channel. The simulated configuration the app's types are made from
 * has no light, so the service's document types none of it: these types are the Thing's own, as
 * Control's are (P1.26).
 */
import { isObject } from './records'

/** The light's Thing. */
export const LIGHT = 'illumination'

/** How a channel is set, as `light` lists it. */
export interface ChannelLight {
  /** The channel's name. */
  readonly channel: string
  /** Whether it is on. */
  readonly on: boolean
}

/** What `set_led` takes: the LED on or off. */
export interface SetLed {
  /** On or off. */
  readonly led_on: boolean
}

/** The channels `light` lists, as far as they read. */
export function channelsOf(light: unknown): ChannelLight[] {
  if (!Array.isArray(light)) return []
  return light
    .filter(isObject)
    .filter((one) => typeof one.channel === 'string' && typeof one.on === 'boolean')
    .map((one) => ({ channel: one.channel as string, on: one.on as boolean }))
}

/** Whether any channel `light` lists is on: undefined if it can't be read. */
export function lit(light: unknown): boolean | undefined {
  if (!Array.isArray(light)) return undefined
  return channelsOf(light).some((one) => one.on)
}
