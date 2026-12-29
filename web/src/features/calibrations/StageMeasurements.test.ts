// Settings › Stage's measurements (P3.12), against the fake service: the range of motion and
// the backlash the server measured, or none; an end found at a limit said beside it; each run
// after its question, and a run that fails said with why; the zero set after recentring with the
// user's word, or not; the backlash applied as `backlash_steps` with the user's word, z's kept,
// or refused; and a record measured on another stage.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { problem } from '../../api/testing'
import { mountWith, type Mounted } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import StageMeasurements from './StageMeasurements.vue'
import {
  CalibrationService,
  button,
  dialog,
  job,
  notices,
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

/** The part, shown once the stage's record is read. */
async function show(parts: CalibrationParts = {}) {
  const service = new CalibrationService(parts)
  const m = mountWith(service, StageMeasurements)
  mounted.push(m)
  await until(() => {
    expect(text(m.root)).toContain('Its range of motion')
    expect(text(m.root)).not.toContain('Reading what was measured')
  })
  return { service, m }
}

const range = (m: Mounted) => text(m.find('[aria-labelledby="settings-stage-range"]'))
const backlash = (m: Mounted) => text(m.find('[aria-labelledby="settings-stage-backlash"]'))

describe('Settings › Stage’s measurements', () => {
  it('shows the range and the backlash the server measured, a limit said as one', async () => {
    const { m } = await show()
    expect(range(m)).toContain('its positions as the stage counted then')
    const axes = m.all('[aria-labelledby="settings-stage-range"] li').map(text)
    expect(axes[0]).toMatch(
      /^x: 1,596\.0 µm, 5,107 steps, from −898\.0 µm, found by the image, to 698\.0 µm, found by the image; its middle at −100\.0 µm\./,
    )
    expect(axes[1]).toContain(
      'from −1,200.0 µm, at the search’s bound: a limit, not the stage’s end, to 1,200.0 µm',
    )
    expect(range(m)).toContain('Recentred at')
    await until(() =>
      expect(backlash(m)).toContain(
        'turning back, x loses 4.0 µm, 13 steps; y loses 2.0 µm, 6 steps.',
      ),
    )
    expect(backlash(m)).toContain(
      'The stage compensates now by 0 steps along x, 0 steps along y and 0 steps along z.',
    )
  })

  it('says neither is measured where nothing is kept, with nothing to apply', async () => {
    const { m } = await show({ records: {} })
    expect(range(m)).toContain('It isn’t measured yet.')
    expect(backlash(m)).toContain('It isn’t measured yet.')
    expect(m.all('button').map(text)).not.toContain('Apply it')
  })

  it('measures the range after its question, and says a run that fails, with why', async () => {
    const { service, m } = await show({ records: {} })
    button('Measure the range of motion').click()
    const asked = await until(() => dialog('Measure the range of motion'))
    expect(text(asked)).toContain('It drives x and y to both ends of their travel')
    button('Measure the range of motion', asked).click()
    const going = await service.started('range_of_motion')
    expect(going.input).toEqual({ settings: {} })
    going.end('error', null, 'not_found: the image never moved: is the sample in focus?')
    await until(() =>
      expect(notices(m.root)).toContain(
        'Couldn’t measure the range of motion The image never moved: is the sample in focus?',
      ),
    )
  })

  it('sets the zero after recentring, with the user’s word', async () => {
    const { service, m } = await show()
    button('Recentre').click()
    button('Recentre', await until(() => dialog('Recentre'))).click()
    const going = await service.started('recentre')
    going.end('completed', job('Moved to the middle of the range, x -100.0 µm, y 0.0 µm'))
    const asked = await until(() => dialog('Set the zero here?'))
    expect(text(asked)).toContain('The zero isn’t kept')
    button('Set the zero', asked).click()
    const zero = await service.started('stage', 'set_zero_position')
    expect(zero.input).toEqual({})
    zero.end('completed')
    await until(() =>
      expect(notices(m.root)).toContain(
        'The zero is set Positions count from the middle of the range now, until the server starts again.',
      ),
    )
    expect(service.readsOf('calibration.stage')).toBeGreaterThan(1)
  })

  it('leaves the zero where it was when the user says not now', async () => {
    const { service } = await show()
    button('Recentre').click()
    button('Recentre', await until(() => dialog('Recentre'))).click()
    const going = await service.started('recentre')
    going.end('completed', job('Moved to the middle of the range'))
    button('Not now', await until(() => dialog('Set the zero here?'))).click()
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull())
    expect(service.runsOf('stage', 'set_zero_position')).toEqual([])
  })

  it('says the zero couldn’t be set while the microscope is busy', async () => {
    const { service, m } = await show()
    service.answer('stage', 'set_zero_position', () =>
      problem(409, 'Conflict', 'busy: the instrument is held by `scan`'),
    )
    button('Recentre').click()
    button('Recentre', await until(() => dialog('Recentre'))).click()
    ;(await service.started('recentre')).end('completed', job('Moved to the middle'))
    button('Set the zero', await until(() => dialog('Set the zero here?'))).click()
    await until(() =>
      expect(notices(m.root)).toContain('The microscope is busy The instrument is held by `scan`'),
    )
  })

  it('applies the backlash as measured with the user’s word, keeping z’s', async () => {
    const { service, m } = await show({ backlash: { x: 0, y: 0, z: 5 } })
    await until(() => expect(button('Apply it').disabled).toBe(false))
    button('Apply it').click()
    const asked = await until(() => dialog('Compensate for the backlash?'))
    expect(text(asked)).toContain('13 steps past each target along x, and 6 steps along y')
    button('Apply it', asked).click()
    await until(() =>
      expect(service.writes('stage', 'backlash_steps')).toEqual([{ x: 13, y: 6, z: 5 }]),
    )
    await until(() => expect(notices(m.root)[0]).toMatch(/^The backlash is compensated/))
    await until(() => expect(backlash(m)).toContain('by 13 steps along x, 6 steps along y and 5'))
    expect(backlash(m)).toContain('as measured')
  })

  it('says the stage refused the backlash, with why', async () => {
    const { service, m } = await show()
    service.refuse('stage', 'backlash_steps', 'a compensation is at most 1,000 steps')
    await until(() => expect(button('Apply it').disabled).toBe(false))
    button('Apply it').click()
    button('Apply it', await until(() => dialog('Compensate for the backlash?'))).click()
    await until(() => expect(notices(m.root)[0]).toMatch(/^The stage refused it/))
    expect(notices(m.root)[0]).toContain('a compensation is at most 1,000 steps')
  })

  it('says a record measured on another stage is stale, and applies none of it', async () => {
    const { m } = await show({ travel: 40_000 })
    await until(() => expect(range(m)).toContain('Measured on another stage'))
    expect(range(m)).toContain('It was measured on x travelling 100,000.0 µm.')
    expect(button('Apply it').disabled).toBe(true)
    expect(backlash(m)).toContain('Measure it again first: it was measured on another stage.')
  })
})
