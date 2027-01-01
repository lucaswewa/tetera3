/**
 * The Gallery's viewer filling the screen (P4.09), as microscope's viewer could: the browser's
 * Fullscreen API on the viewer's own element, so that its bar and controls come with it. Leaving
 * it otherwise, as the browser's Escape does, is heard; and a viewer let go leaves it.
 */
import { onScopeDispose, readonly, ref, type Ref } from 'vue'

/** Full screen for one element, while the calling scope lasts. */
export interface FullScreen {
  /** Whether the browser can fill the screen with an element here. */
  readonly offered: boolean
  /** Whether the element fills the screen, as the browser last said: for what is shown. */
  readonly full: Readonly<Ref<boolean>>
  /**
   * Whether the element fills the screen now, as the browser has it: for what is done. The browser
   * fills the screen a little before it says so, and a key pressed between reads this.
   */
  filling(): boolean
  /** The element fills the screen, or stops filling it. */
  toggle(): Promise<void>
  /** The element stops filling the screen, if it does. */
  leave(): Promise<void>
}

/** Full screen for the element `element` gives, in `document`: the page's, unless a test's. */
export function useFullScreen(
  element: () => HTMLElement | null | undefined,
  document: Document = window.document,
): FullScreen {
  const offered = document.fullscreenEnabled === true
  const full = ref(false)
  function filling(): boolean {
    const shown = document.fullscreenElement
    return shown != null && shown === element()
  }
  const heard = () => {
    full.value = filling()
  }
  document.addEventListener('fullscreenchange', heard)

  async function leave(): Promise<void> {
    if (!filling()) return
    // Refused, as when the browser has left it already: nothing fills the screen.
    await document.exitFullscreen().catch(() => {})
  }

  async function toggle(): Promise<void> {
    if (filling()) return leave()
    if (!offered) return
    // Refused, as a browser may without the reader's gesture: the viewer stays as it was.
    await element()
      ?.requestFullscreen()
      .catch(() => {})
  }

  onScopeDispose(() => {
    document.removeEventListener('fullscreenchange', heard)
    void leave()
  })
  return { offered, full: readonly(full), filling, toggle, leave }
}
