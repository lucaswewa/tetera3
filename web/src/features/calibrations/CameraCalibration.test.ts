// Settings › Camera's calibration (P3.12), against the fake service: the camera's calibration and
// each part of the set, from the records the server wrote, or none; each run after its question,
// what it found, a run that fails or finds the microscope busy said with why, a run cancelled,
// and its records read again; a part taken out of the set; the light switched off for the darks
// and on again after; the exposure and gain set again with the user's word; a record measured
// with another setup; a grey camera; a record that can't be read; and a run already going. And
// (P4.12) the camera's own settings shown while the darks' check sets it otherwise; clear glass
// asked for on the simulator in each dialog that needs it; and where the colour chart's middle is,
// in the stage's positions now, from the simulator's truths.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { EVERY } from '../../api'
import { describeThing, invocationRecord, json, problem, type Received } from '../../api/testing'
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

/** What the simulator's truths and the stage say, as the colour matrix's dialog reads them. */
interface Truthful {
  /** Where the stage is, as it counts now, and which of its axes are inverted. */
  readonly at: { readonly x: number; readonly y: number; readonly z: number }
  readonly inverted?: { readonly x: boolean; readonly y: boolean; readonly z: boolean }
  /** Where the view's middle truly is on the slide. */
  readonly seen: { readonly x: number; readonly y: number; readonly z: number }
  /** The chart's middle on the slide, if it lies there; and which axes run the other way. */
  readonly chart?: { readonly x: number; readonly y: number }
  readonly reversed?: { readonly x: boolean; readonly y: boolean }
}

/**
 * The part, on a service that serves the simulator's truths and the stage's position besides, as
 * the simulated instrument does: the calibrations' fake serves neither.
 */
async function showTruths(truth: Truthful) {
  const service = new CalibrationService()
  const routes = service.server.routes
  const listed = routes.get('GET /api/v1/thing_descriptions/') as (r: Received) => Response
  routes.set('GET /api/v1/thing_descriptions/', async (request: Received) => {
    const all = (await listed(request).json()) as Record<string, unknown>
    all.simulation = describeThing('simulation', {
      properties: {
        sample_type: { type: 'string' },
        truths: { type: 'object', readOnly: true },
        camera_truth: { type: 'object', readOnly: true },
      },
    })
    all.stage = describeThing('stage', {
      properties: {
        capabilities: { type: 'object', readOnly: true },
        backlash_steps: { type: 'object' },
        position: { type: 'object', readOnly: true },
        axis_inverted: { type: 'object' },
      },
      actions: { move_relative: { input: { type: 'object' } }, set_zero_position: {} },
    })
    return json(all)
  })
  const reversed = truth.reversed ?? { x: false, y: false }
  routes.set('GET /api/v1/simulation/truths', () =>
    json({
      camera: null,
      stage: [
        { axis: 'x', end: null, at_end: false, reversed: reversed.x, creep_um_min: 0, play_um: 0 },
        { axis: 'y', end: null, at_end: false, reversed: reversed.y, creep_um_min: 0, play_um: 0 },
        { axis: 'z', end: null, at_end: false, reversed: false, creep_um_min: 0, play_um: 0 },
      ],
      surface: null,
      target:
        truth.chart === undefined
          ? null
          : { kind: 'colour_chart', centre: truth.chart, lines: null, patches: [] },
      image_to_stage: null,
    }),
  )
  routes.set('GET /api/v1/simulation/camera_truth', () => json({ stage: truth.seen }))
  routes.set('GET /api/v1/stage/position', () => json(truth.at))
  routes.set('GET /api/v1/stage/axis_inverted', () =>
    json(truth.inverted ?? { x: false, y: false, z: false }),
  )
  const m = mountWith(service, CameraCalibration)
  mounted.push(m)
  await until(() => expect(text(m.root)).toContain('Its calibration'))
  return { service, m }
}

/** What the colour matrix's dialog says of the simulator, once it has said where the chart is. */
async function chartSaid(): Promise<string> {
  button('Fit a colour matrix').click()
  const asked = await until(() => dialog('Fit a colour matrix'))
  return until(() => {
    const said = text(asked)
    expect(said).toContain('its middle is at the stage’s (')
    return said
  })
}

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

  it('shows the camera’s own settings while the darks run, not those their check sets meanwhile', async () => {
    const { service, m } = await show()
    const dark = () => piece(m, 'settings-camera-dark')
    await until(() => expect(dark()).toContain('15.57 ms, gain 1, the camera’s exposure now'))
    button('Take darks').click()
    button('Take darks', await until(() => dialog('Take darks'))).click()
    ;(await service.started('illumination', 'set_led', 0)).end('completed')
    const going = await service.started('dark')
    // Their check that the light is off sets the camera to its shortest exposure, read meanwhile.
    const reads = () => service.server.requests('GET /api/v1/camera/exposure').length
    const before = reads()
    service.values.camera!.exposure = 0.01
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    expect(reads()).toBeGreaterThan(before)
    expect(text(m.root)).not.toContain('The camera is at')
    expect(m.all('button').map(text)).not.toContain('Set them as calibrated')
    expect(dark()).toContain('15.57 ms, gain 1, the camera’s exposure now')

    // The darks end, the camera set back as it was: it is as calibrated all along.
    service.values.camera!.exposure = 15.57
    going.end('completed', job('Took 1 master dark into calibration set 1, as its version 5'))
    ;(await service.started('illumination', 'set_led', 1)).end('completed')
    await until(() => expect(notices(m)[0]).toMatch(/^The darks are taken/))
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    expect(text(m.root)).not.toContain('The camera is at')
    expect(dark()).toContain('15.57 ms, gain 1, the camera’s exposure now')

    // Set otherwise since, the camera is said to be, as after a restart.
    service.values.camera!.exposure = 10
    await until(() => expect(text(m.root)).toContain('The camera is at 10 ms, gain 1 now'))
  })

  it('never shows the check’s exposure, with the light off already, as they end', async () => {
    const { service, m } = await show({ lit: false })
    const shown: string[] = []
    const watching = new MutationObserver(() => shown.push(text(m.root)))
    watching.observe(m.root, { subtree: true, childList: true, characterData: true })
    button('Take darks').click()
    button('Take darks', await until(() => dialog('Take darks'))).click()
    const going = await service.started('dark')
    service.values.camera!.exposure = 0.01
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    service.values.camera!.exposure = 15.57
    going.end('completed', job('Took 1 master dark into calibration set 1, as its version 5'))
    await until(() => expect(notices(m)[0]).toMatch(/^The darks are taken/))
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    watching.disconnect()
    expect(shown.length).toBeGreaterThan(0)
    expect(shown.filter((said) => said.includes('The camera is at'))).toEqual([])
  })

  it('says when the camera is left otherwise by the darks, once they have ended', async () => {
    const { service, m } = await show()
    button('Take darks').click()
    button('Take darks', await until(() => dialog('Take darks'))).click()
    ;(await service.started('illumination', 'set_led', 0)).end('completed')
    const going = await service.started('dark')
    service.values.camera!.exposure = 0.01
    await vi.advanceTimersByTimeAsync(2 * EVERY)
    expect(text(m.root)).not.toContain('The camera is at')
    // Their check didn't set the camera back: what it is now is said, once they have ended.
    going.end('error', null, 'light reaches the sensor: 12 % of full scale')
    ;(await service.started('illumination', 'set_led', 1)).end('completed')
    await until(() => expect(text(m.root)).toContain('The camera is at 0.01 ms, gain 1 now'))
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

  it('asks for clear glass on the simulator in each dialog that needs it', async () => {
    await show({ records: {} })
    for (const label of [
      'Run the camera’s calibration',
      'Take a flat',
      'Take a white balance',
      'Measure the background',
    ]) {
      button(label).click()
      const asked = await until(() => dialog(label))
      expect(text(asked), label).toContain(
        'On the simulator, choose clear glass in Settings › Simulation.',
      )
      button('Cancel', asked).click()
      await until(() => expect(() => dialog(label)).toThrow())
    }
  })

  it('says where the colour chart’s middle is, in the stage’s positions now, on the simulator', async () => {
    // The zero set away from the stage's own, as the wizard sets it at the range's middle.
    await showTruths({ at: { x: 10, y: -20, z: 0 }, seen: { x: 106.9, y: -122.2, z: 5 } })
    expect(await chartSaid()).toContain(
      'On the simulator, choose the colour chart in Settings › Simulation: its middle is at the stage’s (−96.9, 102.2).',
    )
  })

  it('finds the chart where it lies, along axes turned either way', async () => {
    // x inverted by the stage's setting, y run the other way by the simulator's own.
    await showTruths({
      at: { x: 10, y: -20, z: 0 },
      inverted: { x: true, y: false, z: true },
      seen: { x: 106.9, y: -122.2, z: 5 },
      chart: { x: 500, y: 0 },
      reversed: { x: false, y: true },
    })
    expect(await chartSaid()).toContain('its middle is at the stage’s (−383.1, −142.2).')
  })

  it('says only to choose the chart where the truths can’t be read', async () => {
    const { service } = await show()
    button('Fit a colour matrix').click()
    const asked = await until(() => dialog('Fit a colour matrix'))
    expect(text(asked)).toContain(
      'On the simulator, choose the colour chart in Settings › Simulation.',
    )
    await vi.advanceTimersByTimeAsync(100)
    expect(text(asked)).not.toContain('its middle is at')
    expect(service.server.requests('GET /api/v1/simulation/truths')).toEqual([])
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
