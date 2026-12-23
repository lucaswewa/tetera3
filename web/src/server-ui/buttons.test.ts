// A panel's buttons (ADR-0011), against the fake service: each invokes its action with its
// input, once the fields' changes are written, and after its question if it has one; it shows
// its progress beside it or in a dialog, can be cancelled unless it says not, tells its end, and
// asks for the panel again when it changes it. One its Thing lacks is drawn broken.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { problem } from '../api/testing'
import { press, until } from '../ui/testing'
import PanelView from './PanelView.vue'
import { DEBOUNCE } from './bound'
import { Service, mountWith, type Mounted, type ServedThing } from './testing'
import type { ButtonElement, Element } from './types'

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

const after = (ms: number) => vi.advanceTimersByTimeAsync(ms)

const camera: ServedThing = {
  properties: { exposure_ms: { type: 'number' } },
  actions: {
    autofocus: { input: { type: 'object' } },
    capture: { input: { type: 'object' }, output: { type: 'object' } },
    home: {},
  },
  streams: ['lores_mjpeg_stream'],
  values: { exposure_ms: 20 },
}

const autofocus: ButtonElement = {
  kind: 'button',
  action: 'autofocus',
  label: 'Autofocus',
  input: { range_um: 200 },
  success: { message: 'In focus.' },
  refresh: true,
}

/** `elements`, drawn as the camera's panel, with its buttons by their names. */
async function draw(elements: Element[]) {
  const service = new Service({ camera })
  const m = mountWith(service, PanelView, { panel: { elements }, own: 'camera' })
  mounted.push(m)
  await until(() => {
    const buttons = m.all<HTMLButtonElement>('button.button')
    expect(buttons.length).toBeGreaterThan(0)
    expect(buttons.every((b) => !b.disabled)).toBe(true)
  })
  const button = (name: string) => {
    const found = m.all<HTMLButtonElement>('button').find((b) => b.textContent?.trim() === name)
    if (found === undefined) throw new Error(`no button “${name}”`)
    return found
  }
  return { service, m, button }
}

/** The service's first run, once it has one. */
const firstRun = (service: Service) =>
  until(() => {
    expect(service.runs.length).toBeGreaterThan(0)
    return service.runs[0]!
  })

/** The text of each notice, its tone said first. */
const notices = (m: Mounted) => m.all('.notice .title').map((title) => title.textContent)

describe('a button', () => {
  it('runs its action with its input, shows its progress, says it succeeded, and asks for the panel', async () => {
    const { service, m, button } = await draw([autofocus])
    button('Autofocus').click()
    const run = await until(() => {
      expect(service.runs.length).toBe(1)
      return service.runs[0]!
    })
    expect(run.input).toEqual({ range_um: 200 })
    await until(() => expect(m.find('.status').textContent).toBe('Running…'))
    expect(button('Autofocus').disabled).toBe(true)
    run.log('Moving to z = 120 µm')
    await until(() => expect(m.find('.status').textContent).toBe('Moving to z = 120 µm'))
    run.end('completed')
    await until(() => expect(notices(m)).toEqual(['Done: In focus.']))
    expect(m.refreshes()).toBe(1)
    expect(button('Autofocus').disabled).toBe(false)
    expect(m.all('.status')).toEqual([])
  })

  it('can’t be pressed until its Thing is described', async () => {
    const service = new Service({ camera })
    const m = mountWith(service, PanelView, { panel: { elements: [autofocus] }, own: 'camera' })
    mounted.push(m)
    const button = m.find<HTMLButtonElement>('button.button')
    expect(button.disabled).toBe(true)
    await until(() => expect(button.disabled).toBe(false))
  })

  it('asks its question first, and runs only once it is answered yes', async () => {
    const { service, button } = await draw([{ ...autofocus, confirm: 'Move the stage to focus?' }])
    button('Autofocus').click()
    const dialog = await until(() => {
      const found = document.querySelector('[role="dialog"]')
      expect(found?.textContent).toContain('Move the stage to focus?')
      return found!
    })
    expect(dialog.querySelector('h2')?.textContent).toBe('Autofocus')
    button('Cancel').click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    await after(DEBOUNCE)
    expect(service.runs).toEqual([])
    button('Autofocus').click()
    await until(() => expect(document.querySelector('[role="dialog"]')).not.toBeNull())
    const yes = [...document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')].find(
      (b) => b.textContent?.trim() === 'Autofocus',
    )
    yes!.click()
    await until(() => expect(service.runs.length).toBe(1))
  })

  it('runs only once every change the fields hold back is written, and its write answered', async () => {
    const { service, m, button } = await draw([
      { kind: 'number', property: 'exposure_ms', label: 'Exposure' },
      autofocus,
    ])
    const input = m.find<HTMLInputElement>('input[role="spinbutton"]')
    await until(() => expect(input.value).toBe('20'))
    const writing = 'PUT /api/v1/camera/exposure_ms'
    const write = service.server.routes.get(writing)
    let answer = (): void => undefined
    const answered = new Promise<void>((resolve) => (answer = resolve))
    service.server.routes.set(writing, async (request) => {
      await answered
      return typeof write === 'function' ? write(request) : new Response(null, { status: 201 })
    })
    // Answered however the test ends: a write left on its way would hold every later run back.
    try {
      press(input, 'ArrowUp')
      await nextTick()
      button('Autofocus').click()
      await until(() => expect(service.server.requests(writing).length).toBe(1))
      await vi.advanceTimersByTimeAsync(DEBOUNCE)
      expect(service.runs, 'no run while the write is unanswered').toEqual([])
    } finally {
      answer()
    }
    await until(() => expect(service.runs.length).toBe(1))
    expect(service.values.camera?.exposure_ms).toBe(21)
  })

  it('sends no input of its own, so the action is sent what it takes', async () => {
    const { service, button } = await draw([
      { kind: 'button', action: 'capture', label: 'Capture' },
      { kind: 'button', action: 'home', label: 'Home', input: {} },
    ])
    button('Capture').click()
    await until(() => expect(service.runs.length).toBe(1))
    button('Home').click()
    await until(() => expect(service.runs.length).toBe(2))
    expect(service.runs.map((run) => run.input)).toEqual([{}, undefined])
  })

  it('says its output when the panel asks for it', async () => {
    const { service, m, button } = await draw([
      { kind: 'button', action: 'capture', label: 'Capture', success: 'output' },
    ])
    button('Capture').click()
    const run = await firstRun(service)
    run.end('completed', { message: 'Saved 2 frames.' })
    await until(() => expect(notices(m)).toEqual(['Done: Saved 2 frames.']))
    expect(m.refreshes()).toBe(0)
  })

  it('says why it failed, in the service’s words, and that it didn’t run when the instrument is busy', async () => {
    const { service, m, button } = await draw([
      { kind: 'button', action: 'capture', label: 'Capture', success: 'output' },
    ])
    button('Capture').click()
    const run = await firstRun(service)
    run.end('error', null, 'hardware: the camera stopped')
    await until(() => expect(notices(m)).toEqual(['Failed: Capture failed']))
    expect(m.find('.notice .text').textContent).toBe('hardware: the camera stopped')
    expect(m.find('.notice').getAttribute('role')).toBe('alert')
    service.answer('camera', 'capture', () =>
      problem(409, 'GlobalLockBusyError', 'busy: the stage is moving'),
    )
    button('Capture').click()
    await until(() => expect(notices(m)).toEqual(['Warning: Capture didn’t run']))
    expect(m.find('.notice .text').textContent).toBe('busy: the stage is moving')
  })

  it('can be cancelled while it runs, and says so; one that can’t be has no cancel', async () => {
    const { service, m, button } = await draw([
      autofocus,
      { kind: 'button', action: 'capture', label: 'Capture', cancellable: false },
    ])
    button('Autofocus').click()
    await until(() => expect(service.runs.length).toBe(1))
    button('Cancel').click()
    await until(() =>
      expect(service.server.requests('DELETE /api/v1/action_invocations/run-1')).toHaveLength(1),
    )
    await until(() => expect(notices(m)).toEqual(['Note: Autofocus: cancelled']))
    expect(m.refreshes()).toBe(0)
    button('Capture').click()
    await until(() => expect(service.runs.length).toBe(2))
    await until(() => expect(m.find('.status').textContent).toBe('Running…'))
    expect(m.all('button').map((b) => b.textContent?.trim())).not.toContain('Cancel')
  })

  it('shows its progress in a dialog, with the camera’s stream and its log, which may be hidden', async () => {
    const { service, m, button } = await draw([
      { ...autofocus, progress: 'dialog', stream: 'camera' },
    ])
    button('Autofocus').click()
    const run = await firstRun(service)
    run.log('Coarse')
    run.log('Fine')
    const dialog = await until(() => {
      const found = document.querySelector('[role="dialog"]')
      expect(found?.querySelectorAll('[role="log"] li').length).toBe(2)
      return found!
    })
    expect(dialog.querySelector('progress')?.getAttribute('aria-label')).toBe('Autofocus: running')
    expect(dialog.querySelector('canvas')?.getAttribute('aria-label')).toBe(
      'The live image from camera',
    )
    expect(m.all('.status'), 'nothing beside it while the dialog shows').toEqual([])
    button('Hide').click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    await until(() => expect(m.find('.status').textContent).toBe('Fine'))
    run.end('completed')
    await until(() => expect(notices(m)).toEqual(['Done: In focus.']))
  })
})

describe('a button its Thing lacks', () => {
  it('is drawn with its label and why', async () => {
    const service = new Service({ camera })
    const m = mountWith(service, PanelView, {
      panel: {
        elements: [
          { kind: 'button', action: 'calibrate', label: 'Calibrate' },
          { kind: 'button', action: 'capture', label: 'Capture', broken: true },
          { kind: 'button', thing: 'stage', action: 'halt', label: 'Halt' },
        ],
      },
      own: 'camera',
    })
    mounted.push(m)
    await until(() => expect(m.all('[data-broken]').length).toBe(3))
    expect(m.all('[data-broken] .why').map((why) => why.textContent)).toEqual([
      'Not available: camera has no action “calibrate”.',
      'Not available: camera has no action “capture”.',
      'Not available: there is no stage.',
    ])
    expect(m.all('button')).toEqual([])
  })
})
