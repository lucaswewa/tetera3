// A panel's fields, bound through P1.10's client to the fake service (ADR-0011): each shows its
// property's value and keeps up with it; a change is written once changes stop for `DEBOUNCE`
// ms, and a commit writes it at once; a refusal is said in the service's words, and the field
// goes back; a field with `read_back_ms` reads its property again; and one bound to what its
// Thing lacks is drawn broken. Time is Vitest's: a write said to come at once is seen before
// `DEBOUNCE` has gone by.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { press, until } from '../ui/testing'
import PanelView from './PanelView.vue'
import { DEBOUNCE } from './bound'
import { Service, mountWith, type, type Mounted, type ServedThing } from './testing'
import type { Element } from './types'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
const mounted: Mounted[] = []
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
})

/** Lets `ms` of fake time go by, and what it starts run. */
const after = (ms: number) => vi.advanceTimersByTimeAsync(ms)

const camera: ServedThing = {
  properties: {
    exposure_ms: { type: 'number', observable: true },
    gain: { type: 'integer' },
    interval_s: { type: 'number' },
    name: { type: 'string', observable: true },
    flip: { type: 'boolean' },
    objective: { type: 'number' },
    brightness: { type: 'number' },
    serial: { type: 'string', readOnly: true },
  },
  values: {
    exposure_ms: 20,
    gain: 2,
    interval_s: 3725.5,
    name: 'Slide 1',
    flip: false,
    objective: 10,
    brightness: 0.5,
    serial: 'A-1',
  },
}

/** `elements`, drawn as the camera's panel. */
function draw(elements: Element[], things: Record<string, ServedThing> = { camera }) {
  const service = new Service(things)
  const m = mountWith(service, PanelView, { panel: { elements }, own: 'camera' })
  mounted.push(m)
  return { service, m }
}

/** Takes the focus out of `input`, as the browser does: `blur`, then `focusout`. */
function leave(input: HTMLElement): void {
  input.dispatchEvent(new FocusEvent('blur'))
  input.dispatchEvent(new FocusEvent('focusout', { bubbles: true }))
}

const exposure: Element = {
  kind: 'number',
  property: 'exposure_ms',
  label: 'Exposure',
  unit: 'ms',
  min: 1,
  max: 100,
  help: 'How long each frame takes in light.',
}

describe('a number', () => {
  async function drawn(element: Element = exposure) {
    const { service, m } = draw([element])
    const input = m.find<HTMLInputElement>('input[role="spinbutton"]')
    await until(() => expect(input.value).toBe(String(service.values.camera?.exposure_ms)))
    return { service, m, input }
  }

  it('shows its value, label, unit and help, and keeps up as it is told', async () => {
    const { service, m, input } = await drawn()
    expect(m.find('label').textContent).toBe('Exposure')
    expect(m.find('.unit').textContent).toBe('ms')
    expect(m.find('.hint').textContent).toBe('How long each frame takes in light.')
    expect(input.getAttribute('aria-valuetext')).toBe('20 ms')
    await until(() => expect(service.observed('camera')).toBe(true))
    service.tell('camera', 'exposure_ms', 42)
    await until(() => expect(input.value).toBe('42'))
  })

  it('writes what is typed on Enter at once', async () => {
    const { service, input } = await drawn()
    type(input, '35')
    press(input, 'Enter')
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'exposure_ms')).toEqual([35])
    expect(service.values.camera?.exposure_ms).toBe(35)
  })

  it('writes what is typed at once when the focus leaves it', async () => {
    const { service, input } = await drawn()
    type(input, '45')
    leave(input)
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'exposure_ms')).toEqual([45])
  })

  it('writes the last of its steps once they stop for the debounce', async () => {
    const { service, input } = await drawn()
    for (let step = 0; step < 3; step++) {
      press(input, 'ArrowUp')
      await nextTick()
      await after(DEBOUNCE / 3)
    }
    expect(input.value, 'each step shown at once').toBe('23')
    await after(DEBOUNCE - DEBOUNCE / 3 - 1)
    expect(service.writes('camera', 'exposure_ms'), 'nothing while it steps').toEqual([])
    await after(1)
    expect(service.writes('camera', 'exposure_ms')).toEqual([23])
  })

  it('says why the service refused a value, in its words, and goes back', async () => {
    const { service, m, input } = await drawn()
    service.refuse('camera', 'exposure_ms', 'at most 50 ms while it streams')
    type(input, '60')
    press(input, 'Enter')
    await until(() =>
      expect(m.find('.error').textContent).toBe('Couldn’t set it: at most 50 ms while it streams'),
    )
    expect(input.value).toBe('20')
    expect(input.getAttribute('aria-invalid')).toBe('true')
    expect(service.writes('camera', 'exposure_ms')).toEqual([60])
    service.refuse('camera', 'exposure_ms', undefined)
    type(input, '30')
    press(input, 'Enter')
    await until(() => expect(m.all('.error')).toEqual([]))
    expect(input.value).toBe('30')
  })

  it('reads its property again `read_back_ms` after a write is taken', async () => {
    const { service, input } = await drawn({ ...exposure, read_back_ms: 250 })
    await until(() => expect(service.observed('camera')).toBe(true))
    await after(0)
    const reads = service.reads('camera', 'exposure_ms')
    type(input, '35')
    press(input, 'Enter')
    await after(0)
    // The camera rounds it to what it can do, and doesn't say so on its stream.
    service.values.camera!.exposure_ms = 34
    await after(249)
    expect(service.reads('camera', 'exposure_ms')).toBe(reads)
    await after(1)
    expect(service.reads('camera', 'exposure_ms')).toBe(reads + 1)
    await until(() => expect(input.value).toBe('34'))
  })

  it('writes a change it still holds back when it goes from the page', async () => {
    const { service, m, input } = await drawn()
    press(input, 'ArrowDown')
    await nextTick()
    m.unmount()
    mounted.pop()
    await after(0)
    expect(service.writes('camera', 'exposure_ms')).toEqual([19])
  })

  it('takes only whole numbers as an integer, and refuses others before writing', async () => {
    const { service, m } = draw([{ kind: 'integer', property: 'gain', label: 'Gain', step: 1 }])
    const input = m.find<HTMLInputElement>('input[role="spinbutton"]')
    await until(() => expect(input.value).toBe('2'))
    type(input, '2.5')
    press(input, 'Enter')
    await until(() => expect(m.find('.refusal').textContent).toBe('A whole number'))
    await after(DEBOUNCE)
    expect(service.writes('camera', 'gain')).toEqual([])
  })

  it('is entered as hours, minutes and seconds as a duration, its total refused out of range', async () => {
    const { service, m } = draw([
      { kind: 'number', property: 'interval_s', label: 'Interval', input: 'duration_hms', min: 60 },
    ])
    const [hours, minutes, seconds] = m.all<HTMLInputElement>('input[role="spinbutton"]')
    await until(() =>
      expect([hours?.value, minutes?.value, seconds?.value]).toEqual(['1', '2', '5.5']),
    )
    expect(m.find('legend').textContent).toBe('Interval')
    expect(minutes?.getAttribute('aria-label')).toBe('Minutes')
    type(minutes!, '3')
    press(minutes!, 'Enter')
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'interval_s')).toEqual([3785.5])
    type(hours!, '0')
    press(hours!, 'Enter')
    await after(DEBOUNCE - 1)
    type(minutes!, '0')
    press(minutes!, 'Enter')
    await until(() => expect(m.find('.total').textContent).toBe('At least 1 min'))
    await after(DEBOUNCE)
    expect(service.writes('camera', 'interval_s')).toEqual([3785.5, 185.5])
  })

  it('is read only when its Thing doesn’t let it be written', async () => {
    const { m } = draw([{ kind: 'number', property: 'serial', label: 'Serial' }])
    const input = m.find<HTMLInputElement>('input[role="spinbutton"]')
    await until(() => expect(input.readOnly).toBe(true))
  })
})

describe('text', () => {
  const name: Element = { kind: 'text', property: 'name', label: 'Name', max_length: 20 }

  async function drawn(element: Element = name) {
    const { service, m } = draw([element])
    const input = m.find<HTMLInputElement>('input[type="text"]')
    await until(() => expect(input.value).toBe('Slide 1'))
    return { service, m, input }
  }

  it('is written once typing stops for the debounce, and at once on Enter', async () => {
    const { service, input } = await drawn()
    expect(input.maxLength).toBe(20)
    type(input, 'Slide')
    await after(DEBOUNCE / 2)
    type(input, 'Slide 2')
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'name')).toEqual([])
    await after(1)
    expect(service.writes('camera', 'name')).toEqual(['Slide 2'])
    type(input, 'Slide 3')
    press(input, 'Enter')
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'name')).toEqual(['Slide 2', 'Slide 3'])
  })

  it('keeps what the reader types while they are in it, and shows the service’s once they leave', async () => {
    const { service, input } = await drawn()
    await until(() => expect(service.observed('camera')).toBe(true))
    input.dispatchEvent(new FocusEvent('focusin', { bubbles: true }))
    type(input, 'Slide 9')
    service.tell('camera', 'name', 'Renamed')
    await after(DEBOUNCE / 2)
    expect(input.value).toBe('Slide 9')
    leave(input)
    await after(DEBOUNCE / 2 - 1)
    expect(service.writes('camera', 'name'), 'at once, not when the debounce ends').toEqual([
      'Slide 9',
    ])
    expect(input.value).toBe('Slide 9')
  })

  it('may have several lines', async () => {
    const { m } = draw([{ ...name, multiline: true }])
    const area = m.find<HTMLTextAreaElement>('textarea')
    await until(() => expect(area.value).toBe('Slide 1'))
    expect(m.find('label').getAttribute('for')).toBe(area.id)
  })
})

describe('a toggle', () => {
  it('is written at once when it is turned', async () => {
    const { service, m } = draw([{ kind: 'toggle', property: 'flip', label: 'Flip' }])
    const toggle = m.find('[role="switch"]')
    await until(() => expect(toggle.getAttribute('aria-readonly')).toBeNull())
    expect(toggle.getAttribute('aria-checked')).toBe('false')
    toggle.click()
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'flip')).toEqual([true])
    expect(toggle.getAttribute('aria-checked')).toBe('true')
  })

  it('isn’t turned before its value is known', async () => {
    const { service, m } = draw([{ kind: 'toggle', property: 'flip', label: 'Flip' }])
    service.server.routes.set('GET /api/v1/camera/flip', () => new Promise(() => undefined))
    const toggle = m.find('[role="switch"]')
    expect(toggle.getAttribute('aria-readonly')).toBe('true')
    toggle.click()
    await after(DEBOUNCE)
    expect(service.writes('camera', 'flip')).toEqual([])
  })
})

describe('a select', () => {
  const objective: Element = {
    kind: 'select',
    property: 'objective',
    label: 'Objective',
    options: [
      { label: '4×', value: 4 },
      { label: '10×', value: 10.0 },
      { label: 'Oil', value: { lens: 100, oil: true } },
    ],
  }

  it('shows the option its value matches, and writes the one chosen at once', async () => {
    const { service, m } = draw([objective])
    const field = m.find('[role="combobox"]')
    await until(() => expect(field.textContent?.trim()).toBe('10×'))
    press(field, 'Enter')
    const options = await until(() => {
      const found = m.all('[role="option"]')
      expect(found.length).toBe(3)
      return found
    })
    options[2]!.click()
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'objective')).toEqual([{ lens: 100, oil: true }])
  })

  it('shows a value none of its options has, as it is', async () => {
    const { service, m } = draw([objective])
    service.values.camera!.objective = 60
    const field = m.find('[role="combobox"]')
    await until(() => expect(field.textContent?.trim()).toBe('60'))
  })
})

describe('a slider', () => {
  const brightness: Element = {
    kind: 'slider',
    property: 'brightness',
    label: 'Brightness',
    min: 0,
    max: 1,
    unit: 'of full',
  }

  async function drawn() {
    const { service, m } = draw([brightness])
    const input = m.find<HTMLInputElement>('input[type="range"]')
    await until(() => expect(input.disabled).toBe(false))
    return { service, m, input }
  }

  const slide = (input: HTMLInputElement, to: number) => {
    input.value = String(to)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  }

  it('says its value with its unit, and is as near continuous as a thousandth', async () => {
    const { m, input } = await drawn()
    expect(input.value).toBe('0.5')
    expect(input.step).toBe('0.001')
    expect(input.getAttribute('aria-valuetext')).toBe('0.5 of full')
    expect(m.find('.amount').textContent).toBe('0.5 of full')
  })

  it('is written once dragging stops for the debounce, and at once when let go', async () => {
    const { service, input } = await drawn()
    slide(input, 0.6)
    await after(DEBOUNCE / 2)
    slide(input, 0.7)
    await after(DEBOUNCE - 1)
    expect(service.writes('camera', 'brightness')).toEqual([])
    await after(1)
    expect(service.writes('camera', 'brightness')).toEqual([0.7])
    slide(input, 0.8)
    input.dispatchEvent(new Event('change', { bubbles: true }))
    await after(0)
    expect(service.writes('camera', 'brightness')).toEqual([0.7, 0.8])
  })

  it('is written when its key is lifted, not at each step a held key makes', async () => {
    const { service, input } = await drawn()
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    for (const to of [0.501, 0.502, 0.503]) {
      slide(input, to)
      input.dispatchEvent(new Event('change', { bubbles: true }))
      await after(DEBOUNCE / 3)
    }
    expect(service.writes('camera', 'brightness')).toEqual([])
    input.dispatchEvent(new KeyboardEvent('keyup', { key: 'ArrowRight', bubbles: true }))
    await after(0)
    expect(service.writes('camera', 'brightness')).toEqual([0.503])
  })
})

describe('a field its Thing lacks', () => {
  it('is drawn with its label and why, and no control, and the rest works', async () => {
    const { m } = draw([
      { kind: 'number', property: 'nope', label: 'Nope' },
      { kind: 'toggle', property: 'flip', label: 'Flip', broken: true },
      { kind: 'number', thing: 'stage', property: 'x', label: 'X' },
      { kind: 'toggle', property: 'flip', label: 'Flip' },
    ])
    await until(() => expect(m.all('[data-broken]').length).toBe(3))
    expect(m.all('[data-broken] .why').map((why) => why.textContent)).toEqual([
      'Not available: camera has no property “nope”.',
      'Not available: camera has no property “flip”.',
      'Not available: there is no stage.',
    ])
    expect(m.all('[data-broken] .label').map((label) => label.textContent)).toEqual([
      'Nope',
      'Flip',
      'X',
    ])
    expect(m.all('[role="switch"]').length).toBe(1)
  })
})
