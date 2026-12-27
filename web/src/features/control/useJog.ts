/**
 * The stage's jogs (P1.26), ported from microscope's `web/src/control/useJog.ts`: a controller
 * that the D-pad and the keys drive while the calling component is shown, the arrow keys and
 * Page Up and Page Down registered as its shortcuts; the wheel's focusing; and why the last jog
 * failed, until one runs. Losing the window's focus, or the page hidden, releases every key, as
 * their releases would be missed.
 */
import { onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import { messageOf, useThing } from '../../api'
import { useShortcut } from '../../app/shortcuts'
import type { Direction } from '../../ui/DirectionPad.vue'
import { DOWN, FOCUS_DOWN, FOCUS_UP, JogController, LEFT, PAD, RIGHT, UP, type Axes } from './jog'
import { useControlPreferences } from './preferences'
import { JogSender } from './sender'
import { wheelFocus } from './wheel'

/** Each key, where it moves, and what the `?` dialog says it does. */
export const KEYS: readonly (readonly [keys: string, direction: Axes, does: string])[] = [
  ['ArrowUp', UP, 'Move up'],
  ['ArrowDown', DOWN, 'Move down'],
  ['ArrowLeft', LEFT, 'Move left'],
  ['ArrowRight', RIGHT, 'Move right'],
  ['PageUp', FOCUS_UP, 'Focus up'],
  ['PageDown', FOCUS_DOWN, 'Focus down'],
]

/** The keys' heading in the `?` dialog. */
export const SHORTCUTS_GROUP = 'Stage'

/** The stage's jogs, as the Control tab drives them. */
export interface StageJog {
  /** Whether a press is held: the stage keeps moving until it is released. */
  readonly holding: Readonly<Ref<boolean>>
  /**
   * Whether a jog, or a stop, is on its way to the stage: it may move yet, though it is still
   * for a moment, as a jog halts the one before it.
   */
  readonly sending: Readonly<Ref<boolean>>
  /** Why the last jog failed, until one runs. */
  readonly failure: Readonly<Ref<string | undefined>>
  /** A D-pad's button pressed. */
  press(direction: Direction): void
  /** A D-pad's button released. */
  release(direction: Direction): void
  /** The wheel turned over the live image. */
  onWheel(event: WheelEvent): void
}

/** The stage's jogs, from the D-pad, the keys and the wheel, while the calling component lasts. */
export function useJog(): StageJog {
  const stage = useThing('stage')
  const preferences = useControlPreferences()
  const failure = ref<string>()
  const holding = ref(false)
  const sending = ref(false)
  const sender = new JogSender({
    run: async (jog) => {
      await stage.value?.run('jog', jog)
    },
    failed: (error) => (failure.value = messageOf(error)),
    ran: () => (failure.value = undefined),
    busy: (now) => (sending.value = now),
  })
  const controller = new JogController({
    jog: (by) => sender.jog(by),
    stop: () => sender.stop(),
    steps: () => preferences.signedSteps(),
    held: (now) => (holding.value = now),
  })
  const wheel = wheelFocus(
    (z) => sender.jog({ x: 0, y: 0, z }),
    () => preferences.signedSteps().z,
  )

  useShortcut(
    ...KEYS.map(([keys, direction, does]) => ({
      keys,
      description: `${does}; hold to keep moving`,
      group: SHORTCUTS_GROUP,
      run: (event: KeyboardEvent) => {
        if (!event.repeat) controller.press(keys, direction)
      },
    })),
  )
  const onKeyup = (event: KeyboardEvent) => controller.release(event.key)
  const releaseAll = () => controller.releaseAll()
  onMounted(() => {
    window.addEventListener('keyup', onKeyup)
    window.addEventListener('blur', releaseAll)
    document.addEventListener('visibilitychange', releaseAll)
  })
  onBeforeUnmount(() => {
    window.removeEventListener('keyup', onKeyup)
    window.removeEventListener('blur', releaseAll)
    document.removeEventListener('visibilitychange', releaseAll)
    controller.releaseAll()
    wheel.cancel()
  })

  return {
    holding,
    sending,
    failure,
    press: (direction) => controller.press(`pad:${direction}`, PAD[direction]),
    release: (direction) => controller.release(`pad:${direction}`),
    onWheel: wheel.onWheel,
  }
}
