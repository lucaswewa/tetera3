// Dialogs and tooltips: what a dialog says, where the focus goes and how it closes, what it does
// to the page behind, and what it leaves to a list or a tooltip open over it; what a tooltip does
// to its control. Tab kept inside a dialog needs a browser: the gallery's end-to-end spec has it.
import { afterEach, describe, expect, it } from 'vitest'
import { defineComponent, h, ref, toRef } from 'vue'
import Dialog from './Dialog.vue'
import { useLayer } from './modal'
import Select from './Select.vue'
import Tooltip from './Tooltip.vue'
import { mount, press, settle, until, type Mounted } from './testing'

const mounted: Mounted[] = []
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

/**
 * A page with a button that opens the dialog and a live region, and the dialog with `inside` in
 * it and a button of its own; while `kept` is false, the dialog is gone, as a `v-if` takes it.
 */
function page(inside?: () => unknown) {
  const open = ref(false)
  const kept = ref(true)
  const m = mount(
    defineComponent(() => () => [
      h('button', { id: 'opener', onClick: () => (open.value = true) }, 'Open'),
      h('p', { id: 'said', 'aria-live': 'polite' }),
      kept.value
        ? h(
            Dialog,
            {
              open: open.value,
              'onUpdate:open': (now: boolean) => (open.value = now),
              title: 'Move home?',
              description: 'The stage moves to 0, 0, 0.',
            },
            { default: inside, buttons: () => h('button', { id: 'inside' }, 'Move home') },
          )
        : null,
    ]),
  )
  mounted.push(m)
  const opener = m.find<HTMLButtonElement>('#opener')
  const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')
  /** The dialog, opened from its button, once it is shown and has taken the focus. */
  const opened = () => {
    opener.focus()
    opener.click()
    return until(() => {
      const now = dialog()
      expect(now?.contains(document.activeElement), 'the focus in the dialog').toBe(true)
      return now as HTMLElement
    })
  }
  /** Closed, and the focus back on its opener. */
  const closed = () =>
    until(() => {
      expect(open.value).toBe(false)
      expect(dialog()).toBeNull()
      expect(document.activeElement).toBe(opener)
    })
  return { m, open, kept, opener, dialog, opened, closed }
}

/** The dimming behind the dialog. */
const scrim = () => document.querySelector('.ui-scrim') ?? document.body

/** A press of `pointer`'s kind on the dimming, its event given back. */
function pressed(pointer: PointerEventInit) {
  const event = new PointerEvent('pointerdown', { bubbles: true, cancelable: true, ...pointer })
  scrim().dispatchEvent(event)
  return event
}

/** Something open over the dialog while `open` is, as a list (`holds`) or a tooltip. */
const Over = defineComponent({
  props: { open: { type: Boolean, required: true }, holds: { type: Boolean, required: true } },
  setup(props) {
    useLayer(toRef(props, 'open'), props.holds)
    return () => null
  },
})

describe('a dialog', () => {
  it('is named by its title and described by its description, and takes the focus', async () => {
    const { opened } = page()
    const dialog = await opened()
    const title = dialog.querySelector('.ui-dialog-title')
    expect(title?.tagName).toBe('H2')
    expect(dialog.getAttribute('aria-labelledby')).toBe(title?.id)
    expect(title?.textContent).toBe('Move home?')
    const about = dialog.querySelector('.ui-dialog-about')
    expect(dialog.getAttribute('aria-describedby')).toBe(about?.id)
    expect(about?.textContent).toBe('The stage moves to 0, 0, 0.')
  })

  it('closes on Escape, and gives the focus back to what opened it', async () => {
    const { opened, closed } = page()
    await opened()
    press(document.activeElement ?? document.body, 'Escape')
    await closed()
  })

  it('leaves an Escape that something in it has taken', async () => {
    const { open, opened } = page(() =>
      h('input', { id: 'field', onKeydown: (event: KeyboardEvent) => event.preventDefault() }),
    )
    const dialog = await opened()
    press(dialog.querySelector('#field') ?? dialog, 'Escape')
    await settle()
    expect(open.value).toBe(true)
  })

  it('hides the page from a screen reader once the focus is in, and shows it before giving it back', async () => {
    const { m, opener, opened, closed } = page()
    expect(opener.hasAttribute('aria-hidden'), 'before it opens').toBe(false)
    const dialog = await opened()
    await until(() => expect(opener.getAttribute('aria-hidden')).toBe('true'))
    expect(m.find('#said').closest('[aria-hidden="true"]'), 'the live region').toBeNull()
    expect(dialog.closest('[aria-hidden="true"]'), 'the dialog').toBeNull()
    let hiddenAsFocused: Element | null | undefined
    opener.addEventListener('focus', () => (hiddenAsFocused = opener.closest('[aria-hidden]')))
    press(document.activeElement ?? document.body, 'Escape')
    await closed()
    expect(hiddenAsFocused, 'the opener, as the focus came back').toBeNull()
  })

  it('keeps the page from scrolling or taking the pointer while it is open', async () => {
    const { opened, closed } = page()
    await opened()
    await until(() => expect(document.body.style.pointerEvents).toBe('none'))
    expect(document.body.style.overflow).toBe('hidden')
    press(document.activeElement ?? document.body, 'Escape')
    await closed()
    expect(document.body.style.pointerEvents).toBe('')
    expect(document.body.style.overflow).toBe('')
  })

  it('closes on a press beside it, which takes no focus, but not on one for a context menu', async () => {
    const { open, opened, closed } = page()
    await opened()
    pressed({ button: 2, pointerType: 'mouse' })
    pressed({ button: 0, ctrlKey: true, pointerType: 'mouse' })
    await settle()
    expect(open.value, 'after the presses for a context menu').toBe(true)
    expect(pressed({ button: 0, pointerType: 'mouse' }).defaultPrevented).toBe(true)
    await closed()
  })

  it('closes on a touch beside it as the touch ends in a click, and not on one cancelled', async () => {
    const { open, opened, closed } = page()
    await opened()
    pressed({ button: 0, pointerType: 'touch' })
    await settle()
    expect(open.value, 'touched').toBe(true)
    scrim().dispatchEvent(new PointerEvent('pointercancel', { bubbles: true }))
    document.body.click()
    await settle()
    expect(open.value, 'the touch cancelled').toBe(true)
    pressed({ button: 0, pointerType: 'touch' })
    document.body.click()
    await closed()
  })

  it('leaves Escape to a tooltip open over it, and a press beside it as well to a list', async () => {
    const over = ref<'tooltip' | 'list' | undefined>()
    const { open, opened, closed } = page(() => [
      h(Over, { open: over.value === 'tooltip', holds: false }),
      h(Over, { open: over.value === 'list', holds: true }),
    ])
    const dialog = await opened()
    over.value = 'tooltip'
    await settle()
    press(document.activeElement ?? document.body, 'Escape')
    await settle()
    expect(open.value, 'Escape, a tooltip over it').toBe(true)
    over.value = 'list'
    await until(() => expect(dialog.style.pointerEvents, 'a list over it').toBe('none'))
    press(document.activeElement ?? document.body, 'Escape')
    pressed({ button: 0, pointerType: 'mouse' })
    await settle()
    expect(open.value, 'Escape and a press, a list over it').toBe(true)
    over.value = undefined
    await until(() => expect(dialog.style.pointerEvents, 'the list gone').toBe(''))
    press(document.activeElement ?? document.body, 'Escape')
    await closed()
  })

  it("leaves Escape to a select's list open in it, then closes on the next", async () => {
    const choice = ref('4')
    const { open, opened, closed } = page(() =>
      h(Select, {
        label: 'Objective',
        options: [
          { value: '4', label: '4×' },
          { value: '10', label: '10×' },
        ],
        modelValue: choice.value,
        'onUpdate:modelValue': (now: string) => (choice.value = now),
      }),
    )
    const dialog = await opened()
    const field = dialog.querySelector<HTMLElement>('[role="combobox"]') ?? dialog
    field.focus()
    press(field, 'Enter')
    await until(() => expect(document.querySelector('[role="listbox"]'), 'the list').not.toBeNull())
    await until(() => expect(dialog.style.pointerEvents, 'the list open').toBe('none'))
    press(document.activeElement ?? document.body, 'Escape')
    await until(() => expect(document.querySelector('[role="listbox"]'), 'the list').toBeNull())
    expect(open.value, 'the first Escape').toBe(true)
    await until(() => expect(document.activeElement, 'the focus back on the field').toBe(field))
    press(field, 'Escape')
    await closed()
  })

  it('shows the page again and gives the focus back when it goes while open', async () => {
    const { kept, opener, opened } = page()
    await opened()
    await until(() => expect(opener.getAttribute('aria-hidden')).toBe('true'))
    kept.value = false
    await until(() => {
      expect(document.querySelector('[role="dialog"]')).toBeNull()
      expect(document.activeElement).toBe(opener)
    })
    expect(opener.hasAttribute('aria-hidden')).toBe(false)
    expect(document.body.style.pointerEvents).toBe('')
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
