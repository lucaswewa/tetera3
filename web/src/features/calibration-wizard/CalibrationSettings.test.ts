// Settings › Calibration (P3.09), against a fake service: each calibration's state, from its
// record, as the section is shown, with when it was made and what it found, or why it is missing
// or stale; the wizard opened again with every task the microscope serves; the camera's
// exposure and gain set again, on the user's word, where they differ from what its calibration
// settled on; what the camera applies, followed while the section is shown, as the camera tells
// it; and records that couldn't be read, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, ref } from 'vue'
import { useConnectionStore } from '../../api'
import { json, problem } from '../../api/testing'
import { until } from '../../ui/testing'
import CalibrationSettings from './CalibrationSettings.vue'
import {
  WORKFLOWS,
  WizardService,
  button,
  cameraRecord,
  config,
  everyRecord,
  mountWizard,
  stageRecord,
  type MountedWizard,
} from './testing'
import { OFF, OPENS_BY_ITSELF, closeWizard, useAsked, useOpener } from './wizard'

const mounted: MountedWizard[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  localStorage.setItem(OPENS_BY_ITSELF, OFF)
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  closeWizard()
  vi.useRealTimers()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: WizardService): MountedWizard {
  const m = mountWizard(service, CalibrationSettings, { locale: 'en-GB', timeZone: 'UTC' })
  mounted.push(m)
  return m
}

/** Each calibration's entry, by its name, once they are read. */
async function entries(m: MountedWizard): Promise<Map<string, HTMLElement>> {
  await until(() => expect(m.all('.entry')).toHaveLength(4))
  return new Map(m.all('.entry').map((one) => [one.querySelector('h3')!.textContent!, one]))
}

describe('Settings › Calibration', () => {
  it('says where each calibration stands, from its record, and what it found', async () => {
    const service = new WizardService({
      records: { ...everyRecord(), stage: stageRecord({ z: null }), mapping: undefined },
    })
    service.configure({ mode: 1 })
    const m = open(service)
    const shown = await entries(m)
    const state = (name: string) => shown.get(name)!.querySelector('.state')!.textContent
    expect(state('The stage’s z direction')).toBe(
      'Not calibrated: The z direction isn’t confirmed yet.',
    )
    expect(state('The stage’s range')).toBe('Calibrated on 29 Dec 2026, 09:10.')
    expect(shown.get('The stage’s range')!.textContent).toContain(
      'x: from \u2212600 µm to 600 µm; 1200 µm of travel.',
    )
    expect(state('The camera')).toBe(
      'To calibrate again: It was calibrated with another camera, or the camera set up otherwise.',
    )
    expect(state('Camera to stage')).toBe(
      'Not calibrated: The camera isn’t mapped to the stage yet.',
    )
    expect(m.find('.entry[data-need="stale"]')).toBe(shown.get('The camera'))
  })

  it('opens the wizard again with every task the microscope serves', async () => {
    const workflows = WORKFLOWS.filter((one) => one !== 'camera_stage_mapping')
    const m = open(new WizardService({ workflows, records: everyRecord() }))
    const shown = await entries(m)
    expect(shown.get('Camera to stage')!.textContent).toContain(
      'This microscope doesn’t calibrate it.',
    )
    button('Calibrate…', m.root).click()
    expect(useAsked().value).toEqual({ tasks: ['z-direction', 'range', 'camera'] })
    expect(useOpener().value).toBe('settings')
  })

  it('sets the camera’s exposure and gain again, on the user’s word, where they differ', async () => {
    const service = new WizardService({ records: everyRecord() })
    const m = open(service)
    const camera = (await entries(m)).get('The camera')!
    await until(() =>
      expect(camera.textContent).toContain(
        'The camera is set to 10.00 ms at a gain of 1.00 now; its calibration settled on 25.00 ms at a gain of 1.50.',
      ),
    )
    expect(service.writes('camera', 'exposure')).toEqual([])
    button('Set them again', camera).click()
    await until(() => expect(service.writes('camera', 'gain')).toEqual([1.5]))
    expect(service.writes('camera', 'exposure')).toEqual([25])
    await until(() => expect(camera.querySelector('.settled')).toBeNull())
  })

  it('says nothing to set again where the camera is set as it was calibrated', async () => {
    const service = new WizardService({ records: { ...everyRecord(), camera: cameraRecord() } })
    service.configure({ exposure: 25.00004, gain: 1.5 })
    const m = open(service)
    const camera = (await entries(m)).get('The camera')!
    await until(() => expect(service.reads('camera', 'config')).toBeGreaterThan(0))
    await vi.advanceTimersByTimeAsync(10)
    expect(camera.querySelector('.settled')).toBeNull()
  })

  it('follows what the camera applies while shown, as the camera tells it', async () => {
    const service = new WizardService({ records: everyRecord() })
    const m = open(service)
    const shown = await entries(m)
    const state = (name: string) => shown.get(name)!.querySelector('.state')!.textContent
    const camera = shown.get('The camera')!
    await until(() => expect(service.hears('camera')).toBe(true))
    await until(() => expect(camera.querySelector('.settled')).not.toBeNull())
    const reads = service.reads('camera', 'config')
    // Binned otherwise: the camera's calibration is stale, the mapping, which scales, isn't.
    service.configure({ binning: { x: 2, y: 2 } })
    await until(() =>
      expect(state('The camera')).toBe(
        'To calibrate again: It was calibrated with another camera, or the camera set up otherwise.',
      ),
    )
    expect(state('Camera to stage')).toMatch(/^Calibrated on /)
    // In another mode: the mapping's is too, the mode as the camera applied it.
    service.configure({ mode: 1 })
    await until(() =>
      expect(state('Camera to stage')).toBe(
        'To calibrate again: It was mapped with another camera, or in another mode or pixel format.',
      ),
    )
    service.configure({ mode: 0, binning: { x: 1, y: 1 } })
    await until(() => expect(state('The camera')).toMatch(/^Calibrated on /))
    expect(state('Camera to stage')).toMatch(/^Calibrated on /)
    // Set as its calibration settled, from elsewhere: nothing to set again.
    service.configure({ exposure: 25, gain: 1.5 })
    await until(() => expect(camera.querySelector('.settled')).toBeNull())
    // None of it was read: the camera told it.
    expect(service.reads('camera', 'config')).toBe(reads)
  })

  it('reads what the camera applied once, shown with the service already known', async () => {
    const service = new WizardService({ records: everyRecord() })
    // Shown as the user goes to it from another section: its descriptions are read already.
    const section = defineComponent(() => {
      const connection = useConnectionStore()
      return () =>
        connection.descriptions === undefined ? h('p', 'Connecting') : h(CalibrationSettings)
    })
    const m = mountWizard(service, section)
    mounted.push(m)
    await entries(m)
    await until(() => expect(service.hears('camera')).toBe(true))
    await vi.advanceTimersByTimeAsync(10)
    expect(service.reads('camera', 'config')).toBe(1)
  })

  it('lets a reading of what the camera applied go, where the camera told it since', async () => {
    const service = new WizardService({ records: everyRecord() })
    const held: (() => void)[] = []
    service.server.routes.set(
      'GET /api/v1/camera/config',
      () => new Promise<Response>((answer) => held.push(() => answer(json(config())))),
    )
    const m = open(service)
    await until(() => expect(service.hears('camera')).toBe(true))
    await until(() => expect(held.length).toBeGreaterThan(0))
    // Binned otherwise, as the readings were on their way: they read it as it was.
    service.configure({ binning: { x: 2, y: 2 } })
    for (const answer of held.splice(0)) answer()
    const camera = (await entries(m)).get('The camera')!
    await vi.advanceTimersByTimeAsync(10)
    expect(camera.querySelector('.state')!.textContent).toBe(
      'To calibrate again: It was calibrated with another camera, or the camera set up otherwise.',
    )
  })

  it('follows what the camera applies no more once the section is gone', async () => {
    const service = new WizardService({ records: everyRecord() })
    const showing = ref(true)
    const section = defineComponent(
      () => () => (showing.value ? h(CalibrationSettings) : h('p', 'Another section')),
    )
    mounted.push(mountWizard(service, section))
    await until(() => expect(service.hears('camera')).toBe(true))
    showing.value = false
    // The stream of the camera's events stays a second after its last listener leaves.
    await vi.advanceTimersByTimeAsync(1_100)
    expect(service.hears('camera')).toBe(false)
  })

  it('says why the calibrations couldn’t be read', async () => {
    const service = new WizardService()
    service.answer('settings', 'read', () => problem(500, 'Error', 'The settings store is locked.'))
    const m = open(service)
    const notice = await until(() => m.find('.notice'))
    expect(notice.textContent).toContain('The calibrations couldn’t be read')
    expect(notice.textContent).toContain('The settings store is locked.')
  })
})
