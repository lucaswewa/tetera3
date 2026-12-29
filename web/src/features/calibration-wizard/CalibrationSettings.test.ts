// Settings › Calibration (P3.09), against a fake service: each calibration's state, from its
// record, as the section is shown, with when it was made and what it found, or why it is missing
// or stale; the wizard opened again with every task the microscope serves; the camera's
// exposure and gain set again, on the user's word, where they differ from what its calibration
// settled on; and records that couldn't be read, said.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { problem } from '../../api/testing'
import { until } from '../../ui/testing'
import CalibrationSettings from './CalibrationSettings.vue'
import {
  WORKFLOWS,
  WizardService,
  button,
  cameraRecord,
  everyRecord,
  mountWizard,
  stageRecord,
  type MountedWizard,
} from './testing'
import { OFF, OPENS_BY_ITSELF, closeWizard, useAsked } from './wizard'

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
    service.values.camera!.mode = 1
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
    expect(useAsked().value).toEqual({ tasks: ['z-direction', 'range', 'camera'], by: 'settings' })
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
    service.values.camera!.exposure = 25.00004
    service.values.camera!.gain = 1.5
    const m = open(service)
    const camera = (await entries(m)).get('The camera')!
    await until(() => expect(service.reads('camera', 'gain')).toBe(1))
    await vi.advanceTimersByTimeAsync(10)
    expect(camera.querySelector('.settled')).toBeNull()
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
