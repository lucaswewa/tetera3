/**
 * Focusing with the mouse wheel over the live image (P1.26), ported from microscope's
 * `web/src/control/wheel.ts`, in µm in place of its motor's steps.
 */

/** How often the wheel's turns are sent as one jog, ms. */
export const WHEEL_INTERVAL_MS = 100

/** The wheel's turns, its notches, in an event, whatever unit its delta is in. */
export function notches(event: Pick<WheelEvent, 'deltaY' | 'deltaMode'>): number {
  if (event.deltaMode === 1) return event.deltaY / 3 // lines: three to a notch
  if (event.deltaMode === 2) return event.deltaY // pages
  return event.deltaY / 100 // pixels: a hundred to a notch
}

/** `um` to the nanometre, so that turns that cancel out send nothing. */
function nanometres(um: number): number {
  return Math.round(um * 1000) / 1000 || 0
}

/** The wheel's focusing: what takes its events, and what forgets the turns not yet sent. */
export interface WheelFocus {
  readonly onWheel: (event: WheelEvent) => void
  readonly cancel: () => void
}

/**
 * Focusing with the wheel: turned away from you, it focuses up, `step` µm a notch. The turns are
 * added up and sent as one jog every `interval`, as each jog replaces the one before it.
 */
export function wheelFocus(
  jog: (z: number) => void,
  step: () => number,
  interval = WHEEL_INTERVAL_MS,
): WheelFocus {
  let turned = 0
  let timer: ReturnType<typeof setTimeout> | undefined

  function send(): void {
    timer = undefined
    const z = nanometres(-turned * step())
    turned = 0
    if (z !== 0) jog(z)
  }

  return {
    onWheel(event) {
      event.preventDefault()
      turned += notches(event)
      timer ??= setTimeout(send, interval)
    },
    cancel() {
      clearTimeout(timer)
      timer = undefined
      turned = 0
    },
  }
}
