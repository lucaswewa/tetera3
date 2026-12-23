/**
 * Playing a dataset's frames in the viewer, ported from microscope's `web/src/gallery/playback.ts`
 * (its P52). Each frame shows for `seconds` from when it is drawn, so a slow connection slows the
 * playing rather than passing frames over or showing an empty view. At the end it stops, or
 * starts again from the first frame if `loop` is set.
 */
import { onScopeDispose, ref, type Ref } from 'vue'

/** How long each frame shows, unless told, s. */
export const SECONDS = 0.5

/**
 * Playing `count` frames, moving `page` on, the frame shown. The view calls `shown` once it has
 * drawn a frame.
 */
export function usePlayback(page: Ref<number>, count: () => number) {
  const playing = ref(false)
  /** How long each frame shows, s. */
  const seconds = ref(SECONDS)
  const loop = ref(false)
  let timer: ReturnType<typeof setTimeout> | undefined

  function wait() {
    clearTimeout(timer)
    timer = undefined
  }

  /** Frame `drawn` has been drawn: the next follows after `seconds`, while playing. */
  function shown(drawn: number) {
    wait()
    if (!playing.value) return
    timer = setTimeout(() => {
      // Moved on meanwhile: its own frame says when it is drawn.
      if (drawn !== page.value) return
      if (drawn + 1 < count()) page.value = drawn + 1
      else if (loop.value) page.value = 0
      else playing.value = false
    }, seconds.value * 1000)
  }

  /** Plays from the frame shown, or from the first if the last is shown. */
  function play() {
    playing.value = true
    if (page.value === count() - 1 && !loop.value) page.value = 0
    else shown(page.value)
  }

  function pause() {
    playing.value = false
    wait()
  }

  // Once its scope ends, nothing plays, though a frame is drawn after.
  onScopeDispose(pause)
  return { playing, seconds, loop, play, pause, shown }
}
