// Settings › Camera's calibration (P3.12), against the fake service: the camera's calibration and
// each part of the set, from the records the server wrote, or none; each run after its question,
// what it found, a run that fails or finds the microscope busy said with why, a run cancelled,
// and its records read again; a part taken out of the set; the light switched off for the darks
// and on again after; the exposure and gain set again with the user's word; a record measured
// with another setup; a grey camera; a record that can't be read; and a run already going.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { invocationRecord, json, problem } from '../../api/testing'
import { mountWith, type Mounted } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import CameraCalibration from './CameraCalibration.vue'
import {
  CalibrationService,
  MONOCHROME,
  button,
  cameraConfig,
  dialog,
  job,
  notices as noticesIn,
  records,
  text,
  type CalibrationParts,
} from './testing'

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

/** The part, shown once the camera's record is read. */
async function show(parts: CalibrationParts = {}) {
  const service = new CalibrationService(parts)
  const m = mountWith(service, CameraCalibration)
  mounted.push(m)
  await until(() => {
    expect(text(m.root)).toContain('Its calibration')
    expect(text(m.root)).not.toContain('Reading what was measured')
  })
  return { service, m }
}

/** The part of the set titled by `id`. */
const piece = (m: Mounted, id: string) => text(m.find(`[aria-labelledby="${id}"]`))

/** Each notice's words. */
const notices = (m: Mounted) => noticesIn(m.root)

/** Asks `label`'s question, answers it yes, and gives the run it starts. */
async function run(service: CalibrationService, label: string, thing: string, index = 0) {
  button(label).click()
  const asked = await until(() => dialog(label))
  button(label, asked).click()
  return service.started(thing, 'run', index)
}

describe('Settings › Camera’s calibration', () => {
  it('shows what the server measured, each part of the set on its own', async () => {
    const { m } = await show()
    await until(() => expect(piece(m, 'settings-camera-dark')).toContain('16 frames'))
    expect(text(m.root)).toContain(
      'Calibrated with 1,600 × 1,200 pixel frames, in its mode full, at',
    )
    expect(text(m.root)).toContain(
      'It settled on 15.57 ms, gain 1: the bright end at 68 % of full scale.',
    )
    expect(m.all('.steps li').map(text)).toEqual([
      expect.stringMatching(/^The white balance: Took a white balance into calibration set 1/),
      expect.stringMatching(/^The flat field: Took a master flat/),
      expect.stringMatching(/^The background: Measured the background over 400 × 300/),
    ])
    expect(text(m.root)).toContain('The current set is set 1, version 4, made at')
    expect(piece(m, 'settings-camera-dark')).toContain(
      '15.57 ms, gain 1, 16 frames, its mean 100.0, no hot pixels',
    )
    expect(piece(m, 'settings-camera-dark')).toContain(
      'The live view subtracts the one at 15.57 ms, gain 1, the camera’s exposure now.',
    )
    expect(piece(m, 'settings-camera-flat')).toContain('A master flat at 15.57 ms, gain 1, less')
    expect(piece(m, 'settings-camera-white-balance')).toContain(
      'Its gains: red × 1.000, green × 1.026, blue × 2.748',
    )
    expect(piece(m, 'settings-camera-colour')).toContain('within ΔE 0.06 of their references')
    expect(piece(m, 'settings-camera-background')).toContain('over 400 × 300 binned pixels')
    // The camera is as calibrated: nothing to set again.
    expect(text(m.root)).not.toContain('Set them as calibrated')
  })

  it('says what isn’t measured where nothing is kept, with nothing to take out', async () => {
    const { m } = await show({ records: {} })
    await until(() => expect(text(m.root)).toContain('It isn’t calibrated yet.'))
    expect(text(m.root)).toContain('Nothing is taken yet: the live view corrects nothing.')
    expect(piece(m, 'settings-camera-dark')).toContain('None: the live view subtracts no dark.')
    expect(piece(m, 'settings-camera-flat')).toContain('None: the live view divides by no flat.')
    expect(piece(m, 'settings-camera-colour')).toContain('It is fitted after the white balance')
    expect(piece(m, 'settings-camera-background')).toContain('It isn’t measured yet.')
    expect(m.all('button').filter((b) => /^Take (it|them) out$/.test(text(b)))).toEqual([])
  })

  it('runs the camera’s calibration after its question, says what it found, and reads again', async () => {
    const { service, m } = await show({ records: {} })
    button('Run the camera’s calibration').click()
    const asked = await until(() => dialog('Run the camera’s calibration'))
    expect(text(asked)).toContain('On the simulator, choose clear glass in Settings › Simulation')
    const reads = service.readsOf('calibration.camera')
    button('Run the camera’s calibration', asked).click()
    const going = await service.started('camera_calibration')
    expect(going.input).toEqual({ settings: {} })
    going.log('25%, white balance, 1 of 3: Taking the white balance')
    await until(() => {
      const progress = dialog('Run the camera’s calibration').querySelector('progress')
      expect(progress?.value).toBe(0.25)
    })
    service.kept['calibration.camera'] = records()['calibration.camera']!
    going.end('completed', job('Calibrated the camera: 15.57 ms, gain 1.'))
    await until(() =>
      expect(notices(m)).toContain(
        'The camera is calibrated Calibrated the camera: 15.57 ms, gain 1.',
      ),
    )
    await until(() => expect(service.readsOf('calibration.camera')).toBeGreaterThan(reads))
    await until(() => expect(text(m.root)).toContain('Calibrated with 1,600 × 1,200 pixel frames'))
  })

  it('says a run that fails, with why', async () => {
    const { service, m } = await show()
    const going = await run(service, 'Fit a colour matrix', 'colour_matrix')
    going.end(
      'error',
      null,
      'invalid_argument: the colour matrix is fitted to white-balanced colours, and the camera’s calibration set has no white balance',
    )
    await until(() =>
      expect(notices(m)).toContain(
        'Couldn’t fit a colour matrix The colour matrix is fitted to white-balanced colours, and the camera’s calibration set has no white balance',
      ),
    )
  })

  it('says the microscope is busy, with what holds it', async () => {
    const { service, m } = await show({ lit: false })
    service.answer('dark', 'run', () =>
      problem(409, 'Conflict', 'busy: the instrument is held by `autofocus`'),
    )
    button('Take darks').click()
    button('Take darks', await until(() => dialog('Take darks'))).click()
    await until(() =>
      expect(notices(m)).toContain('The microscope is busy The instrument is held by `autofocus`'),
    )
    expect(button('Take darks').disabled).toBe(false)
  })

  it('switches the light off for the darks, and on again once they are taken', async () => {
    const { service, m } = await show({ exposure: 10 })
    button('Take darks').click()
    const asked = await until(() => dialog('Take darks'))
    expect(text(asked)).toContain('The light is on: it is switched off for the darks, and on')
    button('Take darks', asked).click()
    const off = await service.started('illumination', 'set_led', 0)
    expect(off.input).toEqual({ led_on: false })
    await vi.advanceTimersByTimeAsync(500)
    expect(service.runsOf('dark')).toEqual([])
    off.end('completed')
    const going = await service.started('dark')
    expect(service.runsOf('illumination', 'set_led')).toHaveLength(1)
    going.end('completed', job('Took 1 master dark into calibration set 1, as its version 5'))
    const on = await service.started('illumination', 'set_led', 1)
    expect(on.input).toEqual({ led_on: true })
    on.end('completed')
    await until(() =>
      expect(notices(m)).toContain(
        'The darks are taken Took 1 master dark into calibration set 1, as its version 5',
      ),
    )
  })

  it('says so when the light can’t be switched on again', async () => {
    const { service, m } = await show()
    button('Take darks').click()
    button('Take darks', await until(() => dialog('Take darks'))).click()
    const off = await service.started('illumination', 'set_led', 0)
    off.end('completed')
    const going = await service.started('dark')
    service.answer('illumination', 'set_led', () =>
      problem(500, 'Internal Server Error', 'the light is gone'),
    )
    going.end('completed', job('Took 1 master dark'))
    await until(() =>
      expect(notices(m)).toContain(
        'The darks are taken, but… The light couldn’t be switched on again: the light is gone',
      ),
    )
  })

  it('leaves the light alone while it is off', async () => {
    const { service } = await show({ lit: false })
    button('Take darks').click()
    const asked = await until(() => dialog('Take darks'))
    expect(text(asked)).toContain('The light is off.')
    button('Take darks', asked).click()
    const going = await service.started('dark')
    going.end('completed', job('Took 1 master dark'))
    await until(() => expect(button('Take darks').disabled).toBe(false))
    expect(service.runsOf('illumination', 'set_led')).toEqual([])
  })

  it('takes a part out of the set, after its question', async () => {
    const { service, m } = await show()
    const outs = () => m.all('button').filter((b) => text(b) === 'Take it out')
    await until(() => expect(outs()).toHaveLength(3))
    outs()[0]!.click()
    const asked = await until(() => dialog('Take it out'))
    expect(text(asked)).toContain('Take the flat out of the current set?')
    button('Take it out', asked).click()
    const going = await service.started('flat')
    expect(going.input).toEqual({ settings: { take_out: true } })
    going.end('completed', job('Took the flat out of calibration set 1, as its version 5'))
    await until(() => expect(notices(m)[0]).toMatch(/^The flat is taken out/))
  })

  it('sets the camera’s exposure and gain again as calibrated, with the user’s word', async () => {
    const { service, m } = await show({ exposure: 10 })
    await until(() =>
      expect(text(m.root)).toContain(
        'The camera is at 10 ms, gain 1 now: it doesn’t keep its exposure and gain',
      ),
    )
    button('Set them as calibrated').click()
    const asked = await until(() => dialog('Set the camera as calibrated?'))
    expect(text(asked)).toContain('to 15.57 ms, gain 1, as its calibration settled on?')
    button('Set them', asked).click()
    await until(() => expect(notices(m)[0]).toMatch(/^The camera is set as calibrated/))
    expect(service.writes('camera', 'exposure')).toEqual([15.57])
    expect(service.writes('camera', 'gain')).toEqual([1])
  })

  it('says the camera refused its exposure, with why', async () => {
    const { service, m } = await show({ exposure: 10 })
    service.refuse('camera', 'exposure', 'the exposure is past the camera’s longest')
    button('Set them as calibrated', await until(() => m.find('.unsettled'))).click()
    button('Set them', await until(() => dialog('Set the camera as calibrated?'))).click()
    await until(() => expect(notices(m)[0]).toMatch(/^The camera refused it/))
    expect(notices(m)[0]).toContain('the exposure is past the camera’s longest')
    expect(service.writes('camera', 'gain')).toEqual([])
  })

  it('says a record measured with another setup is stale, and takes the set as missing', async () => {
    const { m } = await show({ mode: 1 })
    await until(() => expect(text(m.root)).toContain('Measured with another setup'))
    expect(text(m.root)).toContain('It was measured with its mode full.')
    expect(text(m.root)).toContain('No set is kept for the camera as it is now')
    expect(piece(m, 'settings-camera-background')).toContain('Measured with another setup')
  })

  it('says a record of another binning is stale, from the camera’s config', async () => {
    const { m } = await show({ config: cameraConfig({ binning: { x: 2, y: 2 } }) })
    await until(() => expect(text(m.root)).toContain('It was measured with no binning.'))
    expect(text(m.root)).toContain('No set is kept for the camera as it is now')
  })

  it('reads the camera’s config once, then follows what it tells: stale as it bins, and back', async () => {
    const { service, m } = await show()
    await until(() => expect(text(m.root)).toContain('The current set is set 1, version 4'))
    expect(text(m.root)).not.toContain('It was measured with')
    await service.configure({ binning: { x: 2, y: 2 } })
    await until(() => expect(text(m.root)).toContain('It was measured with no binning.'))
    expect(text(m.root)).toContain('No set is kept for the camera as it is now')
    await service.configure({ binning: { x: 1, y: 1 } })
    await until(() => expect(text(m.root)).toContain('The current set is set 1, version 4'))
    expect(text(m.root)).not.toContain('It was measured with')
    await vi.advanceTimersByTimeAsync(10_000)
    expect(service.configReads).toBe(1)
  })

  it('takes what the camera tells over a read of its config begun before it', async () => {
    const service = new CalibrationService()
    let answer: (response: Response) => void = () => {}
    service.server.routes.set(
      'GET /api/v1/camera/config',
      () => new Promise<Response>((done) => (answer = done)),
    )
    const m = mountWith(service, CameraCalibration)
    mounted.push(m)
    await until(() => expect(service.configReads).toBe(1))
    await service.configure({ binning: { x: 2, y: 2 } })
    await until(() => expect(text(m.root)).toContain('It was measured with no binning.'))
    answer(json(cameraConfig()))
    await vi.advanceTimersByTimeAsync(500)
    expect(text(m.root)).toContain('It was measured with no binning.')
  })

  it('goes on without the camera’s config where it can’t be read, told by the rest', async () => {
    const service = new CalibrationService({ config: cameraConfig({ binning: { x: 2, y: 2 } }) })
    service.server.routes.set('GET /api/v1/camera/config', () =>
      problem(500, 'Internal Server Error', 'the camera is gone'),
    )
    const m = mountWith(service, CameraCalibration)
    mounted.push(m)
    await until(() => expect(text(m.root)).toContain('The current set is set 1, version 4'))
    expect(text(m.root)).not.toContain('It was measured with')
  })

  it('takes a grey camera’s white balance and colour matrix as having nothing to do', async () => {
    const { m } = await show({ formats: MONOCHROME, records: {} })
    await until(() =>
      expect(piece(m, 'settings-camera-white-balance')).toContain(
        'A grey camera has no colour to balance.',
      ),
    )
    expect(button('Take a white balance').disabled).toBe(true)
    expect(button('Fit a colour matrix').disabled).toBe(true)
    expect(piece(m, 'settings-camera-colour')).not.toContain('take one first')
  })

  it('says why a record couldn’t be read, and reads it again', async () => {
    const service = new CalibrationService()
    service.readFails = 'the settings store is locked'
    const m = mountWith(service, CameraCalibration)
    mounted.push(m)
    await until(() => expect(text(m.root)).toContain('Couldn’t read what was measured'))
    expect(text(m.root)).toContain('The settings store is locked')
    service.readFails = undefined
    button('Try again').click()
    await until(() => expect(text(m.root)).toContain('Calibrated with 1,600 × 1,200'))
  })

  it('says there is nothing to read from without the settings store', async () => {
    const { m } = await show({ settings: false })
    await until(() =>
      expect(text(m.root)).toContain(
        'This microscope keeps no settings to read what was measured from.',
      ),
    )
  })

  it('shuts a question with Escape, running nothing', async () => {
    const { service } = await show()
    button('Take a flat').click()
    const asked = await until(() => dialog('Take a flat'))
    press(asked, 'Escape')
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    expect(service.runs).toEqual([])
  })

  it('cancels a run from its progress', async () => {
    const { service, m } = await show()
    const going = await run(service, 'Take a flat', 'flat')
    button('Cancel', await until(() => dialog('Take a flat'))).click()
    await until(() => expect(going.record.status).toBe('cancelled'))
    await until(() => expect(notices(m)).toContain('Take a flat: cancelled'))
  })

  it('follows a run already going, started from another window, beside its button', async () => {
    const going = invocationRecord('elsewhere', 'running', {
      thing: 'background_detection',
      actionName: 'run',
      log: [],
    })
    const service = new CalibrationService()
    let record = going
    service.server.routes.set('GET /api/v1/background_detection/run', () => json([record]))
    service.server.routes.set('GET /api/v1/action_invocations/elsewhere', () => json(record))
    const m = mountWith(service, CameraCalibration)
    mounted.push(m)
    await until(() => expect(button('Measure the background').disabled).toBe(true))
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    record = { ...record, status: 'completed', output: job('Measured the background') }
    await until(() => expect(notices(m)[0]).toMatch(/^The background is measured/))
  })
})
