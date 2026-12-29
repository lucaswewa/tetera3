// The camera's and the light's parts of the Control tab: the exposure and the gain drawn from the
// panel the camera serves, and nothing else of it, shown to the camera's step, written as they are
// typed, and drawn again as the camera is configured or a vendor feature is set; a panel that
// couldn't be read, read again; no camera, said. The LED
// turned on and off, what was asked shown at once and taken back if refused; its level sent once
// the slider stops, or as it is let go, one change at a time; a light that doesn't dim, with no
// level; and no light, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_POLL } from '../../api'
import { json } from '../../api/testing'
import { DEBOUNCE } from '../../server-ui'
import { type } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { Decoder, Observers } from '../live-image/testing'
import { decimalsOf, toStep } from './camera'
import { CAMERA_PANEL, ControlService, button, key, mountControl } from './testing'
import type { MountedControl } from './testing'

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

/** The tab's part headed `heading`. */
const part = (m: MountedControl, heading: string) => {
  const found = [...m.root.querySelectorAll('.pane > section')].find(
    (s) => s.querySelector('h2')?.textContent === heading,
  )
  if (found === undefined) throw new Error(`no part ${heading}`)
  return found
}

/** The labels in `within`, in order. */
const labels = (within: Element) =>
  [...within.querySelectorAll('label')].map((label) => label.textContent?.trim())

/** The control labelled `label` in `within`. */
const control = <E extends HTMLElement = HTMLInputElement>(within: Element, label: string) => {
  const named = [...within.querySelectorAll('label')].find((l) => l.textContent?.trim() === label)
  const found = named === undefined ? null : document.getElementById(named.htmlFor)
  if (found === null) throw new Error(`no control ${label}`)
  return found as E
}

/** A panel like the camera's, but its exposure's longest `max` ms. */
function panelUpTo(max: number) {
  const panel = structuredClone(CAMERA_PANEL)
  const camera = panel.elements[0] as { elements: { property?: string; max?: number }[] }
  const exposure = camera.elements.find((element) => element.property === 'exposure')
  if (exposure !== undefined) exposure.max = max
  return panel
}

describe('a number shown to its step', () => {
  it('is shown to as many decimals as its step is written with', () => {
    const cases: [number | null | undefined, number | undefined][] = [
      [0.013495, 6],
      [0.027232, 6],
      [0.01, 2],
      [0.1 + 0.2, 1],
      [2.5, 1],
      [1, 0],
      [100, 0],
      [5e-7, 7],
      [0, undefined],
      [-1, undefined],
      [NaN, undefined],
      [Infinity, undefined],
      [null, undefined],
      [undefined, undefined],
    ]
    for (const [step, decimals] of cases) expect(decimalsOf(step), String(step)).toBe(decimals)
  })

  it('is the value to those decimals, or the value as it is with no step', () => {
    expect(toStep(10.000036999999999, 0.013495)).toBe(10.000037)
    expect(toStep(0.30000000000000004, 0.1)).toBe(0.3)
    expect(toStep(12.5, 1)).toBe(13)
    expect(toStep(1.23456789, undefined)).toBe(1.23456789)
    expect(toStep(NaN, 0.01)).toBeNaN()
  })
})

describe('the camera', () => {
  it('draws its exposure and gain from the panel it serves, and nothing else of it', async () => {
    const m = open(new ControlService())
    const camera = part(m, 'Camera')
    await until(() => expect(labels(camera)).toEqual(['Exposure', 'Gain']))
    await until(() => expect(control(camera, 'Exposure').value).toBe('10'))
    expect(control(camera, 'Gain').value).toBe('1')
    expect(camera.textContent).toContain('How long each frame is exposed.')
    expect(camera.querySelectorAll('h3')).toHaveLength(0)
  })

  it('writes the exposure as it is typed', async () => {
    const service = new ControlService()
    const m = open(service)
    const camera = part(m, 'Camera')
    const exposure = await until(() => control(camera, 'Exposure'))
    await until(() => expect(exposure.value).toBe('10'))
    type(exposure, '25')
    key('keydown', 'Enter', exposure)
    await until(() => expect(service.writes('camera', 'exposure')).toEqual([25]))
  })

  it('shows the exposure to the camera’s step, as the Alvium’s 10 ms is 10.000036999999999', async () => {
    const service = new ControlService()
    const panel = structuredClone(CAMERA_PANEL)
    const group = panel.elements[0] as { elements: { property?: string; step?: number }[] }
    const shown = group.elements.find((element) => element.property === 'exposure')
    if (shown !== undefined) shown.step = 0.013495
    service.tell('camera', 'manual_camera_settings', panel)
    service.tell('camera', 'exposure', 10.000036999999999)
    const m = open(service)
    const camera = part(m, 'Camera')
    const exposure = await until(() => control(camera, 'Exposure'))
    await until(() => expect(exposure.value).toBe('10.000037'))
    expect(exposure.getAttribute('aria-valuenow')).toBe('10.000037')
    // Left as it is shown, nothing is written; typed, what was typed is.
    key('keydown', 'Enter', exposure)
    await vi.advanceTimersByTimeAsync(DEBOUNCE)
    expect(service.writes('camera', 'exposure')).toEqual([])
    type(exposure, '20.000001')
    key('keydown', 'Enter', exposure)
    await until(() => expect(service.writes('camera', 'exposure')).toEqual([20.000001]))
  })

  it('draws the panel again as the camera is configured', async () => {
    const service = new ControlService()
    const m = open(service)
    const camera = part(m, 'Camera')
    await until(() =>
      expect(control(camera, 'Exposure').getAttribute('aria-valuemax')).toBe('10000'),
    )
    await until(() => expect(service.hears('camera')).toBe(true))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(1)
    service.tell('camera', 'manual_camera_settings', panelUpTo(500))
    service.event('camera', 'configured', { mode: 1 })
    await until(() => expect(control(camera, 'Exposure').getAttribute('aria-valuemax')).toBe('500'))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(2)
  })

  it('draws the panel again as a vendor feature is set, which can change its ranges', async () => {
    const service = new ControlService()
    const m = open(service)
    const camera = part(m, 'Camera')
    await until(() =>
      expect(control(camera, 'Exposure').getAttribute('aria-valuemax')).toBe('10000'),
    )
    await until(() => expect(service.hears('camera')).toBe(true))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(1)
    service.tell('camera', 'manual_camera_settings', panelUpTo(500))
    service.event('camera', 'feature_set', { name: 'DeviceLinkThroughputLimit', value: 50e6 })
    await until(() => expect(control(camera, 'Exposure').getAttribute('aria-valuemax')).toBe('500'))
    expect(service.reads('camera', 'manual_camera_settings')).toBe(2)
  })

  it('says its panel couldn’t be read, and reads it again', async () => {
    const service = new ControlService()
    const routes = service.server.routes
    const served = routes.get('GET /api/v1/camera/manual_camera_settings')
    routes.set('GET /api/v1/camera/manual_camera_settings', () =>
      json({ detail: 'not_found: the camera has gone' }, 404),
    )
    const m = open(service)
    const camera = part(m, 'Camera')
    const notice = await until(() => {
      const found = camera.querySelector('.notice')
      expect(found?.textContent).toContain('Couldn’t read the camera’s settings')
      return found
    })
    expect(notice?.textContent).toContain('not_found: the camera has gone')
    if (served !== undefined) routes.set('GET /api/v1/camera/manual_camera_settings', served)
    button('Try again', camera).click()
    await until(() => expect(labels(camera)).toEqual(['Exposure', 'Gain']))
  })

  it('says when it has no exposure or gain to set, and when there is no camera', async () => {
    const service = new ControlService()
    service.tell('camera', 'manual_camera_settings', { elements: [CAMERA_PANEL.elements[2]] })
    const m = open(service)
    await until(() =>
      expect(part(m, 'Camera').textContent).toContain('The camera has no exposure or gain to set.'),
    )
    const without = open(new ControlService({ camera: false }))
    await until(() =>
      expect(part(without, 'Camera').textContent).toContain('This microscope has no camera.'),
    )
  })
})

describe('the light', () => {
  /** The service's runs followed to their ends: their last poll read. */
  const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

  it('says when there is none to control', async () => {
    const m = open(new ControlService())
    await until(() =>
      expect(part(m, 'Light').textContent).toContain('This microscope has no light to control.'),
    )
  })

  it('turns the LED on and off, showing what was asked at once', async () => {
    const service = new ControlService({ light: { dimmable: true } })
    const m = open(service)
    const light = part(m, 'Light')
    const on = await until(() => control<HTMLButtonElement>(light, 'On'))
    expect(on.getAttribute('role')).toBe('switch')
    await until(() => expect(service.observed('illumination')).toBe(true))
    expect(on.getAttribute('aria-checked')).toBe('false')
    on.click()
    await until(() => expect(service.runsOf('illumination', 'set_led')).toHaveLength(1))
    expect(service.runsOf('illumination', 'set_led')[0]?.input).toEqual({ led_on: true })
    await nextTick()
    expect(on.getAttribute('aria-checked')).toBe('true')
    service.tell('illumination', 'led_on', true)
    service.runsOf('illumination', 'set_led')[0]?.end('completed', true)
    await polled()
    expect(on.getAttribute('aria-checked')).toBe('true')
    on.click()
    await until(() => expect(service.runsOf('illumination', 'set_led')).toHaveLength(2))
    expect(service.runsOf('illumination', 'set_led')[1]?.input).toEqual({ led_on: false })
  })

  it('takes back what the light refused, and says why', async () => {
    const service = new ControlService({ light: { dimmable: true } })
    const m = open(service)
    const light = part(m, 'Light')
    const on = await until(() => control<HTMLButtonElement>(light, 'On'))
    on.click()
    await until(() => expect(service.runsOf('illumination', 'set_led')).toHaveLength(1))
    service.runsOf('illumination', 'set_led')[0]?.end('error', null, 'busy: a scan holds the lock')
    await polled()
    await until(() => expect(light.querySelector('.notice')?.textContent).toContain('busy'))
    expect(light.querySelector('.notice')?.textContent).toContain('The microscope is busy')
    expect(on.getAttribute('aria-checked')).toBe('false')
  })

  it('sends its level once the slider stops, or as it is let go, one at a time', async () => {
    const service = new ControlService({ light: { dimmable: true } })
    const m = open(service)
    const light = part(m, 'Light')
    const level = await until(() => control(light, 'Level'))
    await until(() => expect(level.value).toBe('50'))
    expect(level.getAttribute('aria-valuetext')).toBe('50 %')
    const slide = (to: number) => {
      level.value = String(to)
      level.dispatchEvent(new Event('input', { bubbles: true }))
    }
    slide(60)
    slide(70)
    await vi.advanceTimersByTimeAsync(DEBOUNCE - 1)
    expect(service.runsOf('illumination', 'set_led')).toEqual([])
    await vi.advanceTimersByTimeAsync(1)
    await until(() => expect(service.runsOf('illumination', 'set_led')).toHaveLength(1))
    expect(service.runsOf('illumination', 'set_led')[0]?.input).toEqual({
      led_on: false,
      level: 0.7,
    })
    slide(30)
    level.dispatchEvent(new Event('change', { bubbles: true }))
    await nextTick()
    expect(level.getAttribute('aria-valuetext')).toBe('30 %')
    expect(service.runsOf('illumination', 'set_led'), 'one at a time').toHaveLength(1)
    service.runsOf('illumination', 'set_led')[0]?.end('completed', false)
    await polled()
    await until(() => expect(service.runsOf('illumination', 'set_led')).toHaveLength(2))
    expect(service.runsOf('illumination', 'set_led')[1]?.input).toEqual({
      led_on: false,
      level: 0.3,
    })
  })

  it('has no level where it doesn’t dim', async () => {
    const service = new ControlService({ light: { dimmable: false } })
    const m = open(service)
    const light = part(m, 'Light')
    await until(() => expect(labels(light)).toEqual(['On']))
    await vi.advanceTimersByTimeAsync(0)
    expect(labels(light)).toEqual(['On'])
  })
})
