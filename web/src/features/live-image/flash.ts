/**
 * The live image's flash, as a capture is taken, after microscope's `web/src/live/flash.ts`.
 * Each live image flashes on its own at the capture's event, which the service sends whoever
 * started the capture: another tab, another browser, a script or a workflow. A page may also
 * flash every live image at once, as a capture button does as it is pressed.
 */
import { readonly, ref, type Ref } from 'vue'

/** A Thing's event, as a live image follows it. */
export interface ThingEventName {
  readonly thing: string
  readonly event: string
}

/**
 * The capture's event: the `preview` Thing's `captured`. `preview` serves the live image's
 * streams and the capture buffer (ADR-0021, P1.23), so a live image follows one Thing for both.
 * P1.23 and P1.24 send it; if they name it otherwise, it changes here alone.
 */
export const CAPTURE_EVENT: ThingEventName = { thing: 'preview', event: 'captured' }

/** How long a flash is drawn, ms: its fade, then nothing until it goes. */
export const FLASH_MS = 400

const flashes = ref(0)

/** Flashes every live image shown, as a capture is taken. */
export function flashLiveImages(): void {
  flashes.value += 1
}

/** How many times every live image has been flashed: each flashes as it grows. */
export function useFlashes(): Readonly<Ref<number>> {
  return readonly(flashes)
}
