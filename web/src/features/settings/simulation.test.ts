// Settings, Simulation (P1.28): a picture laid on the simulated slide, its bytes put to the upload
// the simulation links, what the slide then shows said, and the panel read again; a picture the
// service refuses, said in its words; one going up as the tab is left, given up; no picture while
// the camera isn't the simulator's, or while no upload is linked; the simulation's panel, its
// faults cleared from it; and what holds the microscope while the stage can't be homed.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { never } from '../../api/testing'
import { until } from '../../ui/testing'
import { Decoder, Observers } from '../live-image/testing'
import { SettingsService, UPLOAD, button, mountSettings, statusOf } from './testing'
import type { MountedSettings, SettingsParts } from './testing'

const mounted: MountedSettings[] = []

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

async function open(service = new SettingsService()): Promise<MountedSettings> {
  const m = await mountSettings(service, '/settings/simulation')
  mounted.push(m)
  return m
}

/** The simulation's section. */
const simulation = (m: MountedSettings) => m.find('.simulation')

/** The file's field, once the section shows it. */
const fileField = (m: MountedSettings) =>
  until(() => {
    const found = simulation(m).querySelector<HTMLInputElement>('input[type="file"]')
    if (found === null) throw new Error('no file to choose')
    return found
  })

/** A PNG's first bytes, as a file named `name`. */
const png = (name = 'slide.png') =>
  new File([Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)], name, {
    type: 'image/png',
  })

/** `file` chosen in `input`, as the browser's own dialog chooses it. */
function choose(input: HTMLInputElement, file: File): void {
  Object.defineProperty(input, 'files', { value: [file], configurable: true })
  input.dispatchEvent(new Event('change', { bubbles: true }))
}

/** The button that lays the picture on the slide, whatever it says. */
const layButton = (m: MountedSettings) => {
  const found = simulation(m).querySelector<HTMLButtonElement>('.upload .actions button')
  if (found === null) throw new Error('no button to lay it on the slide')
  return found
}

describe('a picture on the slide', () => {
  it('is put as its bytes, and what the slide shows is said, its panel read again', async () => {
    const service = new SettingsService()
    const m = await open(service)
    const input = await fileField(m)
    expect(input.accept).toBe('image/png,image/jpeg,image/tiff,.png,.jpg,.jpeg,.tif,.tiff')
    const label = simulation(m).querySelector(`label[for="${input.id}"]`)
    expect(label?.textContent?.trim()).toBe('A picture to lay on the slide')
    expect(layButton(m).disabled).toBe(true)
    const file = png()
    choose(input, file)
    await until(() => expect(layButton(m).disabled).toBe(false))
    layButton(m).click()
    await until(() => expect(service.uploads).toHaveLength(1))
    const [sent] = service.uploads
    expect(sent?.method).toBe('PUT')
    expect(sent?.url.pathname).toBe(UPLOAD)
    expect(sent?.url.searchParams.get('name')).toBe('slide.png')
    expect(sent?.type).toBe('image/png')
    expect(sent?.body).toBe(file)
    const laid = await until(() => {
      const found = simulation(m).querySelector('.said .notice')
      expect(found?.textContent).toContain('Laid on the slide')
      return found
    })
    expect(laid?.textContent).toContain('slide.png, 64 × 48 pixels.')
    // The panel names the picture now on the slide.
    await until(() =>
      expect(simulation(m).querySelector('.panel-column')?.textContent).toContain(
        'slide.png: 64 × 48 pixels.',
      ),
    )
    expect(layButton(m).textContent?.trim()).toBe('Lay it on the slide')
  })

  it('says why the service refused it, in its words', async () => {
    const service = new SettingsService()
    service.refuseUploads('The file isn’t a picture this simulation can read.')
    const m = await open(service)
    const input = await fileField(m)
    choose(input, png('notes.png'))
    await until(() => expect(layButton(m).disabled).toBe(false))
    layButton(m).click()
    const refused = await until(() => {
      const found = simulation(m).querySelector('.upload > .notice')
      expect(found?.textContent).toContain('The picture wasn’t laid')
      return found
    })
    expect(refused?.textContent).toContain('The file isn’t a picture this simulation can read.')
    expect(simulation(m).querySelector('.said .notice')).toBeNull()
    expect(layButton(m).disabled).toBe(false)
  })

  it('waits while one goes up, and gives it up as the tab is left', async () => {
    const service = new SettingsService()
    service.server.routes.set(`PUT ${UPLOAD}`, () => never())
    const m = await open(service)
    const input = await fileField(m)
    choose(input, png())
    await until(() => expect(layButton(m).disabled).toBe(false))
    layButton(m).click()
    await until(() => expect(layButton(m).textContent?.trim()).toBe('Laying it on the slide…'))
    expect(layButton(m).disabled).toBe(true)
    expect(input.disabled).toBe(true)
    const [request] = service.server.requests(`PUT ${UPLOAD}`)
    expect(request?.signal?.aborted).toBe(false)
    mounted.splice(0).forEach((one) => one.unmount())
    expect(request?.signal?.aborted).toBe(true)
  })

  it('isn’t offered while the camera isn’t the simulator’s', async () => {
    const parts: SettingsParts = { simulation: { stage: true, camera: false } }
    const m = await open(new SettingsService(parts))
    await until(() =>
      expect(simulation(m).querySelector('.panel-column')?.textContent).toContain(
        'The simulated instrument.',
      ),
    )
    expect(simulation(m).querySelector('input[type="file"]')).toBeNull()
    expect(simulation(m).querySelector('#settings-simulation-picture')).toBeNull()
  })

  it('isn’t offered while the simulation links no upload', async () => {
    const m = await open(new SettingsService({ upload: false }))
    await until(() =>
      expect(simulation(m).textContent).toContain(
        'This simulation takes no picture: its description links no upload.',
      ),
    )
    expect(simulation(m).querySelector('input[type="file"]')).toBeNull()
  })
})

describe('the simulation’s panel', () => {
  it('is drawn, and clears the faults', async () => {
    const service = new SettingsService()
    const m = await open(service)
    const panel = await until(() => {
      const found = simulation(m).querySelector<HTMLElement>('.panel-column')
      expect(found?.textContent).toContain('The simulated instrument.')
      return found
    })
    const headings = [...(panel?.querySelectorAll('h3') ?? [])].map((h) => h.textContent?.trim())
    expect(headings).toEqual(['Sample', 'Faults'])
    if (panel !== null && panel !== undefined) button('Clear the faults', panel).click()
    await until(() => expect(service.runs.map((run) => run.action)).toEqual(['clear']))
    expect(service.runs[0]?.thing).toBe('simulation')
  })

  it('says what holds the microscope while the stage can’t be homed', async () => {
    const service = new SettingsService()
    service.values.status!.status = statusOf('Homing the stage')
    const m = await open(service)
    await until(() =>
      expect(simulation(m).querySelector('.busy .notice')?.textContent).toContain(
        'The microscope is busy: Homing the stage',
      ),
    )
    expect(simulation(m).querySelector('.busy')?.textContent).toContain(
      'The stage can’t be homed until it ends.',
    )
  })
})
