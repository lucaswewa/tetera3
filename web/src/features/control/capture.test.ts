// Capturing from the Control tab: a run of the `capture` workflow as it is set, from its button or
// `c`, the live image flashing as it is pressed, the button keeping the focus as it captures; once
// it is taken, its name and first download from the Gallery, or that it is kept if the Gallery
// can't say; the busy instrument and a failed capture said; and a microscope that can't capture,
// said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { LONGEST_POLL } from '../../api'
import { ROOT } from '../../api/testing'
import { until } from '../../ui/testing'
import Control from '../../views/Control.vue'
import { Decoder, Observers } from '../live-image/testing'
import {
  ControlService,
  button,
  captureJob,
  datasetId,
  details,
  field,
  key,
  mountControl,
} from './testing'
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

/** The capture's part of the tab. */
const part = (m: MountedControl) => m.find('.capture')

/** The capture's run, once asked for. */
const run = (service: ControlService) => until(() => service.runsOf('capture', 'run')[0]!)

/** The service's runs followed to their ends: their last poll read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

describe('capturing', () => {
  it('runs the capture as it is set, flashing the live image as it is pressed', async () => {
    const service = new ControlService()
    service.described.set(datasetId(1), details(1))
    const m = open(service)
    const capture = await until(() => {
      const found = button('Capture', part(m))
      expect(found.disabled).toBe(false)
      return found
    })
    expect(m.all('[data-flash]')).toEqual([])
    capture.click()
    await nextTick()
    expect(m.all('.live-image [data-flash]')).toHaveLength(1)
    expect(capture.textContent?.trim()).toBe('Capturing…')
    // It takes no press, but stays enabled: a disabled button would drop the focus.
    expect(capture.getAttribute('aria-disabled')).toBe('true')
    expect(capture.disabled).toBe(false)
    const taken = await run(service)
    expect(taken.input).toEqual({ settings: {} })
    capture.click()
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('capture', 'run'), 'pressed while it captures').toHaveLength(1)

    taken.end('completed', captureJob(1))
    await polled()
    const notice = await until(() => part(m).querySelector('.notice')!)
    expect(notice.getAttribute('role')).toBe('status')
    expect(notice.textContent).toContain('Captured')
    expect(notice.textContent).toContain('Capture 1 is kept in the Gallery.')
    const link = notice.querySelector('a')!
    expect(link.textContent).toBe('Picture (JPEG)')
    expect(link.href).toBe(new URL(`captures/${datasetId(1)}/artifacts/preview.jpg`, ROOT).href)
    expect(link.hasAttribute('download')).toBe(true)
    const asked = service.server.requests('POST /api/v1/gallery/details')
    expect(asked.map((r) => JSON.parse(r.body ?? 'null') as unknown)).toEqual([
      { dataset: datasetId(1) },
    ])
    expect(button('Capture', part(m)).disabled).toBe(false)
    expect(button('Capture', part(m)).hasAttribute('aria-disabled')).toBe(false)

    button('Dismiss: Captured', part(m)).click()
    await nextTick()
    expect(part(m).querySelector('.notice')).toBeNull()
  })

  it('captures by `c` as Capture does, the button keeping the focus as it captures', async () => {
    const service = new ControlService()
    service.described.set(datasetId(3), details(3))
    const m = open(service)
    const capture = await until(() => {
      const found = button('Capture', part(m))
      expect(found.disabled).toBe(false)
      return found
    })
    capture.focus()
    key('keydown', 'c', capture)
    await nextTick()
    expect(m.all('.live-image [data-flash]')).toHaveLength(1)
    const taken = await run(service)
    expect(taken.input).toEqual({ settings: {} })
    expect(capture.disabled).toBe(false)
    expect(document.activeElement).toBe(capture)
    key('keydown', 'c', capture)
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('capture', 'run'), '`c` while it captures').toHaveLength(1)
    taken.end('completed', captureJob(3))
    await polled()
    await until(() =>
      expect(part(m).querySelector('.notice')?.textContent).toContain('Capture 3 is kept'),
    )
    expect(document.activeElement).toBe(capture)
    // Typed in a field, `c` is a letter.
    const x = field('Move to', 'x')
    key('keydown', 'c', x)
    await vi.advanceTimersByTimeAsync(0)
    expect(service.runsOf('capture', 'run')).toHaveLength(1)
  })

  it('says the capture is kept when the Gallery can’t say what it is', async () => {
    const service = new ControlService()
    const m = open(service)
    await until(() => expect(button('Capture', part(m)).disabled).toBe(false))
    button('Capture', part(m)).click()
    ;(await run(service)).end('completed', captureJob(2))
    await polled()
    const notice = await until(() => part(m).querySelector('.notice')!)
    expect(notice.textContent).toContain('The capture is kept in the Gallery.')
    expect(notice.querySelector('a')).toBeNull()
  })

  it('says when the microscope is busy, and why a capture failed, clearing it at the next', async () => {
    const service = new ControlService()
    const m = open(service)
    await until(() => expect(button('Capture', part(m)).disabled).toBe(false))
    button('Capture', part(m)).click()
    ;(await run(service)).end('error', null, 'busy: the instrument is held by “Stack”')
    await polled()
    const busy = await until(() => part(m).querySelector('.notice')!)
    expect(busy.getAttribute('role')).toBe('alert')
    expect(busy.textContent).toContain('The microscope is busy')
    expect(busy.textContent).toContain('busy: the instrument is held by “Stack”')

    await until(() => expect(button('Capture', part(m)).disabled).toBe(false))
    button('Capture', part(m)).click()
    await nextTick()
    expect(part(m).querySelector('.notice'), 'a new try clears what failed').toBeNull()
    await until(() => expect(service.runsOf('capture', 'run')).toHaveLength(2))
    service.runsOf('capture', 'run')[1]?.end('error', null, 'hardware: the camera stopped')
    await polled()
    await until(() =>
      expect(part(m).querySelector('.notice')?.textContent).toContain('Couldn’t capture'),
    )
  })

  it('says when the microscope can’t capture', async () => {
    const service = new ControlService({ capture: false })
    const m = open(service)
    await until(() =>
      expect(part(m).textContent).toContain('This microscope can’t capture: it has no camera.'),
    )
    expect(button('Capture', part(m)).disabled).toBe(true)
  })
})
