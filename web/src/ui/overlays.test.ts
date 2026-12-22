// Dialogs and tooltips: what a dialog says, where the focus goes and how it closes; what a
// tooltip does to its control. A press beside a dialog, and Tab kept inside it, need a browser:
// the gallery's end-to-end spec has them.
import { afterEach, describe, expect, it } from 'vitest'
import { defineComponent, h, ref } from 'vue'
import Dialog from './Dialog.vue'
import Tooltip from './Tooltip.vue'
import { mount, press, until, type Mounted } from './testing'

const mounted: Mounted[] = []
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

/** A page with a button that opens the dialog, and the dialog with a button of its own. */
function page() {
  const open = ref(false)
  const m = mount(
    defineComponent(() => () => [
      h('button', { id: 'opener', onClick: () => (open.value = true) }, 'Open'),
      h(
        Dialog,
        {
          open: open.value,
          'onUpdate:open': (now: boolean) => (open.value = now),
          title: 'Move home?',
          description: 'The stage moves to 0, 0, 0.',
        },
        { buttons: () => h('button', { id: 'inside' }, 'Move home') },
      ),
    ]),
  )
  mounted.push(m)
  const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')
  /** The dialog, once it is shown and has taken the focus. */
  const shown = () =>
    until(() => {
      const now = dialog()
      expect(now?.contains(document.activeElement), 'the focus in the dialog').toBe(true)
      return now as HTMLElement
    })
  return { m, open, dialog, shown }
}

describe('a dialog', () => {
  it('is named by its title and described by its description, and takes the focus', async () => {
    const { m, shown } = page()
    const opener = m.find<HTMLButtonElement>('#opener')
    opener.focus()
    opener.click()
    const dialog = await shown()
    const title = dialog.querySelector('.ui-dialog-title')
    expect(dialog.getAttribute('aria-labelledby')).toBe(title?.id)
    expect(title?.textContent).toBe('Move home?')
    const about = dialog.querySelector('.ui-dialog-about')
    expect(dialog.getAttribute('aria-describedby')).toBe(about?.id)
  })

  it('closes on Escape, and gives the focus back to what opened it', async () => {
    const { m, open, dialog, shown } = page()
    const opener = m.find<HTMLButtonElement>('#opener')
    opener.focus()
    opener.click()
    await shown()
    press(document.activeElement ?? document.body, 'Escape')
    await until(() => {
      expect(open.value).toBe(false)
      expect(dialog()).toBeNull()
      expect(document.activeElement).toBe(opener)
    })
  })
})

describe('a tooltip', () => {
  it('draws nothing of its own around its control until it shows', () => {
    const m = mount(
      Tooltip,
      { text: 'Takes a picture' },
      {
        default: () => h('button', { type: 'button' }, 'Capture'),
      },
    )
    mounted.push(m)
    expect(m.root.innerHTML.replace(/<!--[^>]*-->/g, '').trim()).toMatch(
      /^<button[^<]*>Capture<\/button>$/,
    )
    expect(document.querySelector('.ui-tooltip')).toBeNull()
  })
})
