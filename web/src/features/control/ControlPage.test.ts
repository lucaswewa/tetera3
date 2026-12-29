// The Control tab (P1.26), after microscope's test of its Control page: its parts under their
// headings, beside the live image; the stage jogged by the D-pad, the arrow keys and Page Up and
// Down, a step for a tap and on while held, and by the wheel over the image, as far and which way
// the preferences say; one jog at a time, the latest winning; why a jog failed, said until one
// runs; the keys let go as the window loses the focus or the tab is left, and left to a field
// being typed in; and its keys listed for the `?` dialog.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { invocationRecord, json } from '../../api/testing'
import { type } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { Decoder, Observers } from '../live-image/testing'
import { JOG_INTERVAL_MS } from './jog'
import { CONTROL_PREFERENCES_KEY } from './preferences'
import { STOP } from './sender'
import { ControlService, button, field, key, mountControl, pointer } from './testing'
import type { MountedControl } from './testing'
import { WHEEL_INTERVAL_MS } from './wheel'

const mounted: MountedControl[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: ControlService): MountedControl {
  const m = mountControl(service, Control)
  mounted.push(m)
  return m
}

/** The tab, once it knows where the stage is. */
async function ready(service = new ControlService()): Promise<MountedControl> {
  const m = open(service)
  await until(() => expect(m.find('[data-axis="x"]').textContent).toBe('x 0.0'))
  return m
}

const jog = (x: number, y: number, z: number) => ({ x, y, z, stop: false })

describe('the Control tab', () => {
  it('shows its parts under their headings, beside the live image', async () => {
    const m = await ready()
    const tab = m.find('section.control-tab')
    const heading = m.find('h1')
    expect(heading.textContent).toBe('Control')
    expect(heading.classList.contains('visually-hidden')).toBe(true)
    expect(tab.getAttribute('aria-labelledby')).toBe(heading.id)
    const parts = m.all('.pane > section')
    expect(parts.map((part) => part.querySelector('h2')?.textContent)).toEqual([
      'Stage',
      'Focus',
      'Capture',
      'Camera',
      'Light',
      'Steps',
    ])
    for (const part of parts) {
      expect(part.getAttribute('aria-labelledby')).toBe(part.querySelector('h2')?.id)
    }
    expect(m.find('.image .live-image')).toBeDefined()
  })

  it('lists its keys for the ? dialog: the stage’s and autofocus under Stage, then capture', async () => {
    const m = await ready()
    const listed = m.shortcuts.shortcuts.value.map((s) => [s.group, s.keys, s.description])
    expect(listed).toEqual([
      ['Stage', 'ArrowUp', 'Move up; hold to keep moving'],
      ['Stage', 'ArrowDown', 'Move down; hold to keep moving'],
      ['Stage', 'ArrowLeft', 'Move left; hold to keep moving'],
      ['Stage', 'ArrowRight', 'Move right; hold to keep moving'],
      ['Stage', 'PageUp', 'Focus up; hold to keep moving'],
      ['Stage', 'PageDown', 'Focus down; hold to keep moving'],
      ['Stage', 'a', 'Autofocus'],
      ['Capture', 'c', 'Capture'],
    ])
    mounted.splice(mounted.indexOf(m), 1)
    m.unmount()
    expect(m.shortcuts.shortcuts.value).toEqual([])
  })

  it('jogs a step for each key tapped, as the image shows the stage', async () => {
    const service = new ControlService()
    await ready(service)
    const taps: [string, ReturnType<typeof jog>][] = [
      ['ArrowUp', jog(0, -100, 0)],
      ['ArrowDown', jog(0, 100, 0)],
      ['ArrowLeft', jog(-100, 0, 0)],
      ['ArrowRight', jog(100, 0, 0)],
      ['PageUp', jog(0, 0, 5)],
      ['PageDown', jog(0, 0, -5)],
    ]
    for (const [name, sent] of taps) {
      const before = service.jogs().length
      key('keydown', name)
      key('keyup', name)
      await until(() => expect(service.jogs().slice(before)).toEqual([sent]))
    }
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS * 3)
    expect(service.jogs()).toHaveLength(taps.length)
  })

  it('keeps moving while a key is held, ignoring its repeats, and stops as it is let go', async () => {
    const service = new ControlService()
    await ready(service)
    key('keydown', 'ArrowRight')
    await until(() => expect(service.jogs()).toEqual([jog(100, 0, 0)]))
    window.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', repeat: true, cancelable: true }),
    )
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS)
    await until(() => expect(service.jogs()).toEqual([jog(100, 0, 0), jog(500, 0, 0)]))
    key('keyup', 'ArrowRight')
    await until(() => expect(service.jogs().at(-1)).toEqual(STOP))
    expect(service.jogs()).toHaveLength(3)
  })

  it('stops a held jog as the window loses the focus, or the page is hidden', async () => {
    const service = new ControlService()
    await ready(service)
    for (const leave of [
      () => window.dispatchEvent(new Event('blur')),
      () => document.dispatchEvent(new Event('visibilitychange')),
    ]) {
      key('keydown', 'PageUp')
      await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS)
      await until(() => expect(service.jogs().at(-1)).toEqual(jog(0, 0, 25)))
      leave()
      await until(() => expect(service.jogs().at(-1)).toEqual(STOP))
      // The key still held, its repeats as the focus comes back move nothing; nor its release.
      const sent = service.jogs().length
      window.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'PageUp', repeat: true, cancelable: true }),
      )
      await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS * 2)
      key('keyup', 'PageUp')
      await vi.advanceTimersByTimeAsync(0)
      expect(service.jogs()).toHaveLength(sent)
    }
    expect(
      service.jogs().filter((one) => JSON.stringify(one) === JSON.stringify(STOP)),
    ).toHaveLength(2)
  })

  it('stops a held jog as the tab is left', async () => {
    const service = new ControlService()
    const m = await ready(service)
    key('keydown', 'ArrowLeft')
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS)
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(-500, 0, 0)))
    mounted.splice(mounted.indexOf(m), 1)
    m.unmount()
    await until(() => expect(service.jogs().at(-1)).toEqual(STOP))
  })

  it('leaves the keys to a field being typed in', async () => {
    const service = new ControlService()
    await ready(service)
    const x = field('Move to', 'x')
    key('keydown', 'ArrowUp', x)
    key('keydown', 'PageDown', x)
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS)
    expect(service.jogs()).toEqual([])
    expect(x.value).toBe('1')
  })

  it('jogs a step for a tap of the D-pad, and keeps moving while one is held', async () => {
    const service = new ControlService()
    await ready(service)
    const right = button('Move right')
    pointer('pointerdown', right)
    pointer('pointerup', right)
    await until(() => expect(service.jogs()).toEqual([jog(100, 0, 0)]))
    const focus = button('Focus down')
    pointer('pointerdown', focus)
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(0, 0, -5)))
    await vi.advanceTimersByTimeAsync(JOG_INTERVAL_MS * 2)
    await until(() => expect(service.jogs().slice(2)).toEqual([jog(0, 0, -25), jog(0, 0, -25)]))
    pointer('pointerup', focus)
    await until(() => expect(service.jogs().at(-1)).toEqual(STOP))
    // From the keyboard, a press is a step.
    button('Move up').dispatchEvent(new MouseEvent('click', { detail: 0, bubbles: true }))
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(0, -100, 0)))
  })

  it('jogs as far and which way the preferences say, changed in the tab too', async () => {
    localStorage.setItem(
      CONTROL_PREFERENCES_KEY,
      JSON.stringify({ steps: { x: 20, y: 30, z: 1 }, invert: { x: true, y: false, z: true } }),
    )
    const service = new ControlService()
    await ready(service)
    expect(field('Step per press', 'x').value).toBe('20')
    key('keydown', 'ArrowRight')
    key('keyup', 'ArrowRight')
    await until(() => expect(service.jogs()).toEqual([jog(-20, 0, 0)]))
    key('keydown', 'PageUp')
    key('keyup', 'PageUp')
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(0, 0, -1)))

    const x = field('Step per press', 'x')
    type(x, '50')
    key('keydown', 'Enter', x)
    key('keydown', 'ArrowRight')
    key('keyup', 'ArrowRight')
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(-50, 0, 0)))
    field('Move the other way', 'x').click()
    await nextTick()
    key('keydown', 'ArrowRight')
    key('keyup', 'ArrowRight')
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(50, 0, 0)))
    expect(JSON.parse(localStorage.getItem(CONTROL_PREFERENCES_KEY) ?? 'null')).toEqual({
      steps: { x: 50, y: 30, z: 1 },
      invert: { x: false, y: false, z: true },
    })
  })

  it('focuses with the wheel over the live image, a step a notch', async () => {
    const service = new ControlService()
    const m = await ready(service)
    const image = m.find('.image')
    const turn = new WheelEvent('wheel', { deltaY: -200, cancelable: true, bubbles: true })
    m.find('.image .live-image').dispatchEvent(turn)
    expect(turn.defaultPrevented).toBe(true)
    image.dispatchEvent(new WheelEvent('wheel', { deltaY: -100, bubbles: true }))
    await vi.advanceTimersByTimeAsync(WHEEL_INTERVAL_MS)
    await until(() => expect(service.jogs()).toEqual([jog(0, 0, 15)]))
    image.dispatchEvent(new WheelEvent('wheel', { deltaY: 3, deltaMode: 1, bubbles: true }))
    await vi.advanceTimersByTimeAsync(WHEEL_INTERVAL_MS)
    await until(() => expect(service.jogs().at(-1)).toEqual(jog(0, 0, -5)))
  })

  it('forgets the wheel’s turns not yet sent as the tab is left', async () => {
    const service = new ControlService()
    const m = await ready(service)
    m.find('.image').dispatchEvent(new WheelEvent('wheel', { deltaY: -100, bubbles: true }))
    mounted.splice(mounted.indexOf(m), 1)
    m.unmount()
    await vi.advanceTimersByTimeAsync(WHEEL_INTERVAL_MS * 2)
    expect(service.jogs()).toEqual([])
  })

  it('sends one jog at a time, the latest winning', async () => {
    const service = new ControlService({ holdJogs: true })
    await ready(service)
    for (const name of ['ArrowUp', 'ArrowDown', 'ArrowLeft']) {
      key('keydown', name)
      key('keyup', name)
    }
    await until(() => expect(service.runsOf('stage', 'jog')).toHaveLength(1))
    await nextTick()
    expect(service.jogs()).toEqual([jog(0, -100, 0)])
    service.runsOf('stage', 'jog')[0]?.end('completed', { x: 0, y: -100, z: 0 })
    await vi.advanceTimersByTimeAsync(1_000)
    await until(() => expect(service.jogs()).toEqual([jog(0, -100, 0), jog(-100, 0, 0)]))
  })

  it('says why a jog failed, until one runs', async () => {
    const service = new ControlService()
    const m = await ready(service)
    const refusal = invocationRecord('jog-refused', 'error', {
      thing: 'stage',
      actionName: 'jog',
      error: { title: 'Error', status: 409, detail: 'busy: the stage is homing: halt it to jog' },
    })
    service.answer('stage', 'jog', () => json(refusal, 201))
    key('keydown', 'ArrowUp')
    key('keyup', 'ArrowUp')
    await until(() => {
      const notice = m.find('.notice')
      expect(notice.textContent).toContain('The stage didn’t jog')
      expect(notice.textContent).toContain('busy: the stage is homing: halt it to jog')
      expect(notice.getAttribute('role')).toBe('alert')
    })
    const done = invocationRecord('jog-done', 'completed', { thing: 'stage', actionName: 'jog' })
    service.answer('stage', 'jog', () => json(done, 201))
    key('keydown', 'ArrowUp')
    key('keyup', 'ArrowUp')
    await until(() => expect(m.all('.notice')).toEqual([]))
  })
})
