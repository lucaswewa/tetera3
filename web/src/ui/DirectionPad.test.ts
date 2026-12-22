// The D-pad: a press and its release, from the pointer and from the keyboard, each released once.
import { afterEach, describe, expect, it } from 'vitest'
import DirectionPad from './DirectionPad.vue'
import { mount, settle, type Mounted } from './testing'

const mounted: Mounted[] = []
function pad(props: Record<string, unknown> = {}) {
  const m = mount(DirectionPad, props)
  mounted.push(m)
  const button = (label: string) => m.find<HTMLButtonElement>(`button[aria-label="${label}"]`)
  return { m, button }
}
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

const pointer = (type: string, button = 0) =>
  new PointerEvent(type, { button, pointerId: 1, bubbles: true })

describe('the D-pad', () => {
  it('names its group and its six buttons', () => {
    const { m } = pad()
    expect(m.find('[role="group"]').getAttribute('aria-label')).toBe('Move the stage')
    expect([...m.root.querySelectorAll('button')].map((b) => b.getAttribute('aria-label'))).toEqual(
      ['Move up', 'Move left', 'Move right', 'Move down', 'Focus down', 'Focus up'],
    )
  })

  it('presses while the pointer holds a button, and releases it once', async () => {
    const { m, button } = pad()
    const up = button('Move up')
    up.dispatchEvent(pointer('pointerdown'))
    expect(m.emitted.press).toEqual([['up']])
    expect(m.emitted.release).toBeUndefined()
    up.dispatchEvent(pointer('pointerup'))
    up.dispatchEvent(pointer('lostpointercapture'))
    expect(m.emitted.release).toEqual([['up']])
    button('Focus down').dispatchEvent(pointer('pointerdown', 2))
    await settle()
    expect(m.emitted.press).toEqual([['up']])
  })

  it('from the keyboard, presses and releases at once', () => {
    const { m, button } = pad()
    button('Move left').dispatchEvent(new MouseEvent('click', { detail: 0, bubbles: true }))
    expect([m.emitted.press, m.emitted.release]).toEqual([[['left']], [['left']]])
  })

  it('disabled, presses nothing', () => {
    const { m, button } = pad({ disabled: true })
    expect(button('Focus up').disabled).toBe(true)
    button('Focus up').click()
    expect(m.emitted.press).toBeUndefined()
  })
})
