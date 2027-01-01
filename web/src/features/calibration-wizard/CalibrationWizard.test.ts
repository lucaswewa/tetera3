// The calibration wizard (P3.09), against a fake service: it opens by itself on connecting, with
// the tasks whose calibration is missing or stale alone, unless this browser says `off`, the
// service serves nothing it would run, or the tasks were put off in this start; Escape asks
// before it closes; Skip puts a task off; and each task's step runs what it says, its progress
// shown, cancellable, and its end said: done, with what was found, or why not.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_POLL } from '../../api'
import { problem } from '../../api/testing'
import { press, until } from '../../ui/testing'
import { Decoder, Observers } from '../live-image/testing'
import { defineComponent, h } from 'vue'
import CalibrationSettings from './CalibrationSettings.vue'
import CalibrationWizard from './CalibrationWizard.vue'
import {
  STARTED,
  WizardService,
  button,
  cameraRecord,
  dialog,
  everyRecord,
  job,
  mappingRecord,
  mountWizard,
  setsRecord,
  stageRecord,
  type MountedWizard,
} from './testing'
import {
  OFF,
  OPENS_BY_ITSELF,
  PUT_OFF,
  TASKS,
  closeWizard,
  openWizard,
  type WizardTask,
} from './wizard'

const mounted: MountedWizard[] = []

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
  closeWizard()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: WizardService): MountedWizard {
  const m = mountWizard(service, CalibrationWizard)
  mounted.push(m)
  return m
}

/** The page closed, as a reload closes it. */
function leave(m: MountedWizard): void {
  m.unmount()
  mounted.splice(mounted.indexOf(m), 1)
  closeWizard()
}

/** The service's runs followed to their ends: their last poll read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

/** What the page started done, on the fake clock: to hold that something stays as it was. */
const settle = () => vi.advanceTimersByTimeAsync(10)

/** The dialog titled `title`, once it is open. */
const shown = (title: string) =>
  until(() => {
    const found = dialog(title)
    expect(found).toBeDefined()
    return found!
  })

/** The button labelled `label` in `within`, once it is there and can be pressed. */
const ready = (label: string, within?: ParentNode) =>
  until(() => {
    const found = button(label, within)
    expect(found.disabled).toBe(false)
    return found
  })

/** Run `n` of `thing`'s workflow, once it is asked for. */
const runOf = (service: WizardService, thing: string, n = 0) =>
  until(() => {
    const run = service.runsOf(thing)[n]
    expect(run).toBeDefined()
    return run!
  })

/** The page connected: the Things' descriptions read, and taken in. */
async function connected(service: WizardService): Promise<void> {
  await until(() =>
    expect(service.server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1),
  )
  await settle()
}

/** Every record read, once each. */
const allRead = (service: WizardService, times = 1) =>
  until(() => expect(service.asked('settings', 'read')).toHaveLength(5 * times))

/** The wizard opened by another tab with `tasks`, past its welcome: the first task's step. */
async function openAt(service: WizardService, tasks: readonly WizardTask[], title: string) {
  localStorage.setItem(OPENS_BY_ITSELF, OFF)
  open(service)
  await connected(service)
  openWizard(tasks)
  ;(await ready('Start')).click()
  return shown(title)
}

/** The step's notice, once there is one. */
const notice = (step: HTMLElement) =>
  until(() => {
    const found = step.querySelector<HTMLElement>('.notice')
    expect(found).not.toBeNull()
    return found!
  })

describe('opening by itself', () => {
  it('opens on connecting, with the tasks whose calibration is missing or stale alone', async () => {
    const records = { ...everyRecord(), stage: stageRecord({ range: false }), mapping: undefined }
    open(new WizardService({ records }))
    const wizard = await shown('Welcome to your microscope')
    expect(wizard.querySelector('.ui-dialog-about')?.textContent).toBe('Step 1 of 4.')
    const listed = [...wizard.querySelectorAll('.tasks .name')].map((n) => n.textContent)
    expect(listed).toEqual(['The stage’s range', 'Camera to stage'])
    expect(wizard.textContent).toContain('The range isn’t measured yet.')
    expect(wizard.textContent).toContain('A specimen in focus, for camera to stage.')
    expect(wizard.querySelectorAll('.steps .mark')).toHaveLength(4)
    expect(wizard.querySelector('[aria-current="step"]')?.textContent?.trim()).toBe('Welcome')
  })

  it('opens where Settings › Calibration reads the records too, overtaking its reading', async () => {
    const service = new WizardService({ records: { ...everyRecord(), mapping: undefined } })
    const both = defineComponent(() => () => [h(CalibrationWizard), h(CalibrationSettings)])
    mounted.push(mountWizard(service, both))
    const wizard = await shown('Welcome to your microscope')
    expect([...wizard.querySelectorAll('.tasks .name')].map((n) => n.textContent)).toEqual([
      'Camera to stage',
    ])
  })

  it('opens with a task whose record is stale: of the camera in another mode', async () => {
    const service = new WizardService({ records: everyRecord() })
    service.configure({ mode: 1 })
    open(service)
    const wizard = await shown('Welcome to your microscope')
    const listed = [...wizard.querySelectorAll('.tasks .name')].map((n) => n.textContent)
    expect(listed).toEqual(['The camera', 'Camera to stage'])
  })

  it('follows what the camera applies while it is open, and not once it closes', async () => {
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    const service = new WizardService({ records: everyRecord() })
    open(service)
    await connected(service)
    expect(service.hears('camera')).toBe(false)
    openWizard(['camera', 'mapping'])
    const wizard = await shown('Calibrate the microscope')
    await until(() => expect(service.hears('camera')).toBe(true))
    const why = () => [...wizard.querySelectorAll('.why')].map((n) => n.textContent?.trim())
    await until(() => expect(wizard.querySelectorAll('.tasks .name')).toHaveLength(2))
    expect(why()).toEqual([])
    // Read once, as it opened, with the records.
    expect(service.reads('camera', 'config')).toBe(1)
    service.configure({ binning: { x: 2, y: 2 } })
    await until(() =>
      expect(why()).toEqual([
        'It was calibrated with another camera, or the camera set up otherwise.',
      ]),
    )
    closeWizard()
    // The stream of the camera's events stays a second after its last listener leaves.
    await vi.advanceTimersByTimeAsync(1_100)
    expect(service.hears('camera')).toBe(false)
  })

  it('stays closed while this browser says off, reading nothing', async () => {
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    const service = new WizardService()
    open(service)
    await connected(service)
    await settle()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(service.asked('settings', 'read')).toEqual([])
  })

  it('stays closed where the service serves nothing it would run, reading nothing', async () => {
    const service = new WizardService({ workflows: ['autofocus'] })
    open(service)
    await connected(service)
    await settle()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(service.asked('settings', 'read')).toEqual([])
  })

  it('stays closed where every calibration is made', async () => {
    const service = new WizardService({ records: everyRecord() })
    open(service)
    await allRead(service)
    await settle()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
  })
})

describe('closing', () => {
  it('asks first; closed, puts what isn’t calibrated off until the service starts again', async () => {
    const service = new WizardService()
    const first = open(service)
    const wizard = await shown('Welcome to your microscope')
    press(wizard, 'Escape')
    const asking = await shown('Close the calibration wizard?')
    button('Keep calibrating', asking).click()
    await until(() => expect(dialog('Close the calibration wizard?')).toBeUndefined())
    expect(dialog('Welcome to your microscope')).toBeDefined()

    press(wizard, 'Escape')
    button('Close the wizard', await shown('Close the calibration wizard?')).click()
    await until(() => expect(dialog('Welcome to your microscope')).toBeUndefined())
    expect(JSON.parse(localStorage.getItem(PUT_OFF)!)).toEqual({ started: STARTED, tasks: TASKS })

    // A page loaded again, in the same start: it stays closed.
    leave(first)
    const second = open(service)
    await allRead(service, 2)
    await settle()
    expect(document.querySelector('[role="dialog"]')).toBeNull()

    // The service started again: it opens.
    leave(second)
    service.values.system!.started = '2026-12-29T18:00:00Z'
    open(service)
    await shown('Welcome to your microscope')
  })

  it('gives the focus back to what opened it, closed by its question or by Finish', async () => {
    const service = new WizardService({ records: { ...everyRecord(), mapping: undefined } })
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    open(service)
    await connected(service)
    const opener = document.createElement('button')
    opener.textContent = 'Calibrate…'
    document.body.append(opener)

    // Escape, then Close the wizard, which has the focus as it is pressed, by key or pointer.
    opener.focus()
    openWizard(TASKS, 'settings')
    const wizard = await shown('Calibrate the microscope')
    await until(() => expect(wizard.contains(document.activeElement)).toBe(true))
    press(wizard, 'Escape')
    const asking = await shown('Close the calibration wizard?')
    await until(() => expect(asking.contains(document.activeElement)).toBe(true))
    const close = button('Close the wizard', asking)
    close.focus()
    close.click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    await until(() => expect(document.activeElement).toBe(opener))

    // Kept calibrating, the focus goes back into the wizard; finished, back to its opener.
    opener.focus()
    openWizard(['mapping'], 'settings')
    const again = await shown('Calibrate the microscope')
    await until(() => expect(again.contains(document.activeElement)).toBe(true))
    press(again, 'Escape')
    const keep = button('Keep calibrating', await shown('Close the calibration wizard?'))
    keep.focus()
    keep.click()
    await until(() => expect(dialog('Close the calibration wizard?')).toBeUndefined())
    await until(() => expect(again.contains(document.activeElement)).toBe(true))
    ;(await ready('Start', again)).click()
    ;(await ready('Skip')).click()
    const finish = await ready('Finish', await shown('Calibration: what was found'))
    finish.focus()
    finish.click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    await until(() => expect(document.activeElement).toBe(opener))
  })

  it('puts a task skipped off, and goes back and on between the steps', async () => {
    const service = new WizardService({ records: { ...everyRecord(), mapping: undefined } })
    open(service)
    const wizard = await shown('Welcome to your microscope')
    expect(button('Back', wizard).disabled).toBe(true)
    ;(await ready('Start', wizard)).click()
    const step = await shown('Calibration: camera to stage')
    expect(step.querySelector('.ui-dialog-about')?.textContent).toBe('Step 2 of 3.')
    expect(button('Skip', step).classList.contains('outlined')).toBe(true)
    button('Back', step).click()
    await shown('Welcome to your microscope')
    ;(await ready('Start')).click()
    ;(await ready('Skip')).click()
    const done = await shown('Calibration: what was found')
    expect(JSON.parse(localStorage.getItem(PUT_OFF)!)).toEqual({
      started: STARTED,
      tasks: ['mapping'],
    })
    await until(() => expect(done.textContent).toContain('Not calibrated: The camera isn’t mapped'))
    expect(done.textContent).toContain(
      'What isn’t calibrated waits until the microscope next starts.',
    )
    ;(await ready('Finish', done)).click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
  })

  it('cancels a run that goes as it closes', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ range: false }) } })
    const step = await openAt(service, ['range'], 'Calibration: the stage’s range')
    ;(await ready('Measure the range', step)).click()
    const run = await runOf(service, 'range_of_motion')
    expect(button('Skip', step).disabled).toBe(true)
    expect(button('Back', step).disabled).toBe(true)
    press(step, 'Escape')
    const asking = await shown('Close the calibration wizard?')
    expect(asking.textContent).toContain('Its run is cancelled.')
    button('Close the wizard', asking).click()
    await until(() =>
      expect(
        service.server.requests(`DELETE /api/v1/action_invocations/${run.record.id}`),
      ).toHaveLength(1),
    )
    expect(run.record.status).toBe('cancelled')
  })
})

describe('the z direction', () => {
  it('moves z up, asks which way it went, keeps it, and turns z where it went down', async () => {
    const service = new WizardService({
      simulation: { zReversed: true },
      records: { stage: stageRecord({ z: null }) },
    })
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    open(service)
    await connected(service)
    openWizard(['z-direction'])
    const welcome = await shown('Calibrate the microscope')
    expect(welcome.textContent).toContain('This needs a calibration made first:')
    ;(await ready('Start')).click()
    const step = await shown('Calibration: the stage’s z direction')
    expect(button('Skip', step)).toBeDefined()

    ;(await ready('Move z up', step)).click()
    await until(() => expect(step.textContent).toContain('Which way did the stage go?'))
    expect(service.asked('stage', 'move_relative')).toEqual([{ x: 0, y: 0, z: 100 }])
    expect(step.textContent).toContain(
      'On the simulator, which can’t be watched, its carriage went down by 100 µm.',
    )

    service.keep('stage', stageRecord({ z: { seen: 'down', inverted: true } }))
    button('Down', step).click()
    const run = await runOf(service, 'z_direction')
    expect(run.input).toEqual({ settings: { seen: 'down' } })
    // Back where it was, in the frame it moved up in, before z is turned.
    expect(service.asked('stage', 'move_relative')).toEqual([
      { x: 0, y: 0, z: 100 },
      { x: 0, y: 0, z: -100 },
    ])
    expect(service.writes('stage', 'axis_inverted')).toEqual([])
    const kept = { made: '2026-12-29T09:00:00Z', seen: 'down', was_inverted: false, inverted: true }
    run.end(
      'completed',
      job(
        "z went down for a move up, so the stage's z must be inverted for a move up to go up",
        kept,
      ),
    )
    await polled()
    await until(() =>
      expect(service.writes('stage', 'axis_inverted')).toEqual([{ x: false, y: false, z: true }]),
    )
    const said = await notice(step)
    expect(said.getAttribute('role')).toBe('status')
    expect(said.textContent).toContain('Confirming the z direction: done')
    expect(said.textContent).toContain('the stage’s z is inverted now: a move up goes up.')
    await until(() => expect(button('Next', step).classList.contains('primary')).toBe(true))
    expect(step.textContent).toContain('A move up went down.')
    expect(step.textContent).toContain('The stage’s z is inverted.')
  })

  it('leaves z as it is where it went up', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ z: null }) } })
    const step = await openAt(service, ['z-direction'], 'Calibration: the stage’s z direction')
    ;(await ready('Move z up', step)).click()
    service.keep('stage', stageRecord({ z: { seen: 'up', inverted: false } }))
    ;(await ready('Up', step)).click()
    const run = await runOf(service, 'z_direction')
    expect(run.input).toEqual({ settings: { seen: 'up' } })
    const kept = { made: '2026-12-29T09:00:00Z', seen: 'up', was_inverted: false, inverted: false }
    run.end(
      'completed',
      job(
        "z went up for a move up, so the stage's z still isn't inverted: a move up goes up",
        kept,
      ),
    )
    await polled()
    expect((await notice(step)).textContent).toContain("so the stage's z still isn't inverted")
    await until(() => expect(button('Next', step)).toBeDefined())
    expect(service.writes('stage', 'axis_inverted')).toEqual([])
  })
})

describe('the range', () => {
  it('finds each end, recentres and sets the zero, its progress shown, a limit said', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ range: false }) } })
    const step = await openAt(service, ['range'], 'Calibration: the stage’s range')
    expect(step.textContent).toContain('which it focuses as it goes')
    ;(await ready('Measure the range', step)).click()
    const ranged = await runOf(service, 'range_of_motion')
    expect(ranged.input).toEqual({ settings: {} })
    ranged.log('25%, x: finding the end')
    await polled()
    await until(() => expect(step.textContent).toContain('25%, x: finding the end'))
    expect(step.textContent).toContain('Finding each end of x and y…')
    expect(step.querySelector('progress')?.getAttribute('value')).toBe('0.25')
    expect(button('Back', step).disabled).toBe(true)

    // A workflow's summary ends without a full stop: the step ends it as a sentence.
    ranged.end('completed', job('Found each end of x and y'))
    await polled()
    const recentred = await runOf(service, 'recentre')
    service.keep('stage', stageRecord({ maxX: 'travel' }))
    recentred.end('completed', job('Recentred.'))
    await polled()
    await until(() => expect(service.asked('stage', 'set_zero_position')).toHaveLength(1))
    const said = await notice(step)
    expect(said.textContent).toContain('Measuring the range: done')
    expect(said.textContent).toContain('Found each end of x and y. The zero is set at the middle.')
    await until(() =>
      expect(step.textContent).toContain('the stage’s limit of travel, not its end'),
    )
    expect(button('Next', step).disabled).toBe(false)
  })

  it('is cancelled as a whole as it runs: its step on the service, and none after it', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ range: false }) } })
    const step = await openAt(service, ['range'], 'Calibration: the stage’s range')
    ;(await ready('Measure the range', step)).click()
    const ranged = await runOf(service, 'range_of_motion')
    // Followed: its log's line shown, it is the step's run.
    ranged.log('10%, x: finding the end')
    await polled()
    await until(() => expect(step.textContent).toContain('10%, x: finding the end'))
    button('Cancel', step).click()
    await until(() => expect(button('Cancelling…', step).disabled).toBe(true))
    await until(() =>
      expect(
        service.server.requests(`DELETE /api/v1/action_invocations/${ranged.record.id}`),
      ).toHaveLength(1),
    )
    expect(ranged.record.status).toBe('cancelled')
    await polled()
    expect((await notice(step)).textContent).toContain('Measuring the range: cancelled')
    expect(service.runsOf('recentre')).toEqual([])
    expect(service.asked('stage', 'set_zero_position')).toEqual([])
    expect(button('Skip', step).disabled).toBe(false)
  })

  it('is cancelled where Cancel is pressed as its run starts', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ range: false }) } })
    const step = await openAt(service, ['range'], 'Calibration: the stage’s range')
    ;(await ready('Measure the range', step)).click()
    // Asked for, and not yet answered to the page: Cancel is pressed as it starts.
    const ranged = await runOf(service, 'range_of_motion')
    ;(await ready('Cancel', step)).click()
    await until(() => expect(ranged.record.status).toBe('cancelled'))
    await polled()
    expect((await notice(step)).textContent).toContain('Measuring the range: cancelled')
    expect(service.runsOf('recentre')).toEqual([])
  })

  it('says why it didn’t start while another job holds the instrument', async () => {
    const service = new WizardService({ records: { stage: stageRecord({ range: false }) } })
    service.answer('range_of_motion', 'run', () =>
      problem(409, 'GlobalLockBusyError', 'The instrument is held by job 7: a scan.'),
    )
    const step = await openAt(service, ['range'], 'Calibration: the stage’s range')
    ;(await ready('Measure the range', step)).click()
    const said = await notice(step)
    expect(said.getAttribute('role')).toBe('alert')
    expect(said.textContent).toContain('The microscope is busy')
    expect(said.textContent).toContain(
      'Measuring the range didn’t start: The instrument is held by job 7: a scan.',
    )
  })
})

describe('the camera', () => {
  it('takes the specimen off, calibrates, and takes the darks with the light off, on again after', async () => {
    const service = new WizardService({ light: true, simulation: true })
    const step = await openAt(service, ['camera'], 'Calibration: the camera')
    expect(step.textContent).toContain('The wizard turns the light off for the darks')
    ;(await ready('Take the specimen off', step)).click()
    await until(() => expect(service.asked('simulation', 'remove_sample')).toHaveLength(1))
    await until(() => expect(() => button('Take the specimen off', step)).toThrow())

    ;(await ready('Calibrate the camera', step)).click()
    const calibrated = await runOf(service, 'camera_calibration')
    expect(calibrated.input).toEqual({ settings: {} })
    calibrated.end('completed', job('Calibrated the camera at 25 ms'))
    await polled()
    await until(() => expect(service.asked('illumination', 'set_led')).toEqual([{ led_on: false }]))
    const dark = await runOf(service, 'dark')
    dark.end('error', null, 'light reaches the sensor: 12 % of full scale')
    await polled()
    await until(() =>
      expect(service.asked('illumination', 'set_led')).toEqual([
        { led_on: false },
        { led_on: true },
      ]),
    )
    const said = await notice(step)
    expect(said.getAttribute('role')).toBe('alert')
    expect(said.textContent).toContain('Calibrating the camera failed')
    expect(said.textContent).toContain('light reaches the sensor: 12 % of full scale')

    // The darks are taken again alone.
    expect(step.textContent).toContain('The darks are still to take')
    service.keep('camera', cameraRecord())
    service.keep('sets', setsRecord())
    ;(await ready('Take the darks', step)).click()
    const again = await runOf(service, 'dark', 1)
    again.end('completed', job('Took a master dark at 25 ms'))
    await polled()
    expect((await notice(step)).textContent).toContain('Taking the darks: done')
    expect((await notice(step)).textContent).toContain('Took a master dark at 25 ms.')
    expect(service.asked('illumination', 'set_led')).toHaveLength(4)
    await until(() => expect(step.textContent).toContain('Exposure 25.00 ms, gain 1.50.'))
    expect(button('Next', step)).toBeDefined()
  })

  it('says what the calibration and the darks did, each a sentence, one after the other', async () => {
    const service = new WizardService({ light: true, simulation: true })
    const step = await openAt(service, ['camera'], 'Calibration: the camera')
    ;(await ready('Calibrate the camera', step)).click()
    ;(await runOf(service, 'camera_calibration')).end(
      'completed',
      job('Set the exposure to 25 ms, its bright end at 80 % of full scale'),
    )
    await polled()
    service.keep('camera', cameraRecord())
    service.keep('sets', setsRecord())
    ;(await runOf(service, 'dark')).end(
      'completed',
      job('Took 1 master dark into calibration set 1'),
    )
    await polled()
    const said = await notice(step)
    expect(said.textContent).toContain('Calibrating the camera: done')
    expect(said.textContent).toContain(
      'Set the exposure to 25 ms, its bright end at 80 % of full scale. Took 1 master dark into calibration set 1.',
    )
  })

  it('asks for the light off where it has none to switch', async () => {
    const service = new WizardService()
    const step = await openAt(service, ['camera'], 'Calibration: the camera')
    expect(step.textContent).toContain('the light off, or the camera covered')
    ;(await ready('Calibrate the camera', step)).click()
    ;(await runOf(service, 'camera_calibration')).end('completed', job('Calibrated.'))
    await polled()
    await until(() =>
      expect(step.textContent).toContain('Now turn the light off, or cover the camera'),
    )
    expect(service.runsOf('dark')).toEqual([])
    service.keep('camera', cameraRecord())
    service.keep('sets', setsRecord())
    ;(await ready('Take the darks', step)).click()
    ;(await runOf(service, 'dark')).end('completed', job('Took a master dark.'))
    await polled()
    expect((await notice(step)).textContent).toContain('Taking the darks: done')
    await until(() => expect(button('Next', step)).toBeDefined())
  })
})

describe('camera to stage', () => {
  it('puts the specimen back, focuses by a, and maps, showing what it left out', async () => {
    const service = new WizardService({ simulation: true })
    service.values.simulation!.sample_loaded = false
    const step = await openAt(service, ['mapping'], 'Calibration: camera to stage')
    ;(await ready('Put the specimen back', step)).click()
    await until(() => expect(service.asked('simulation', 'load_sample')).toHaveLength(1))

    const map = await ready('Map the camera to the stage', step)
    expect(button('Autofocus', step).getAttribute('aria-keyshortcuts')).toBe('a')
    press(map, 'a')
    const focus = await runOf(service, 'autofocus')
    expect(focus.input).toEqual({ settings: {} })
    focus.end('completed', job('Focused at z = 12.0 µm.'))
    await polled()
    expect((await notice(step)).textContent).toContain('Focused at z = 12.0 µm.')

    ;(await ready('Map the camera to the stage', step)).click()
    const mapped = await runOf(service, 'camera_stage_mapping')
    service.keep('mapping', mappingRecord())
    mapped.end('completed', job('Mapped the camera to the stage.'))
    await polled()
    await until(() => expect(step.textContent).toContain('A pixel is 0.500 µm on the stage.'))
    expect(step.textContent).toContain('One move was left out: the image’s shift was unsure.')
    expect(button('Next', step)).toBeDefined()
  })

  it('says why a run failed', async () => {
    const service = new WizardService()
    const step = await openAt(service, ['mapping'], 'Calibration: camera to stage')
    ;(await ready('Map the camera to the stage', step)).click()
    ;(await runOf(service, 'camera_stage_mapping')).end(
      'error',
      null,
      'invalid_argument: the image didn’t follow the stage: is a specimen in focus?',
    )
    await polled()
    const said = await notice(step)
    expect(said.textContent).toContain('Mapping the camera to the stage failed')
    expect(said.textContent).toContain('is a specimen in focus?')
    expect(button('Skip', step)).toBeDefined()
  })
})
