// What opened a dialog (ADR-0007): the element with the focus as it opens, to give the focus
// back to as it closes. reka-ui gives it back only to a trigger of its own, so ours do it.
import { watch, type Ref } from 'vue'

export interface Opener {
  /** reka-ui's `closeAutoFocus`: its own move refused, the focus given back to the opener. */
  readonly giveBack: (event: Event) => void
}

/** Keeps the opener of the dialog that `open` opens, read before the dialog takes the focus. */
export function useOpener(open: Ref<boolean>): Opener {
  let opener: HTMLElement | null = null
  watch(
    open,
    (now) => {
      if (now)
        opener = document.activeElement instanceof HTMLElement ? document.activeElement : null
    },
    { flush: 'sync', immediate: true },
  )
  return {
    giveBack(event) {
      event.preventDefault()
      if (opener?.isConnected === true) opener.focus()
      opener = null
    },
  }
}
