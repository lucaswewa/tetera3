// Settings › Camera–stage mapping (P3.12), against the fake service: the mapping the server
// measured, its matrix, field of view, pixel and the moves left out, or none; calibrated after
// its question, and read again; checked by a move a quarter of the view each way, which the
// image should follow, refused while the microscope is busy, and blocked without a mapping or
// with one of another setup.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { problem } from '../../api/testing'
import { mountWith, type Mounted } from '../../server-ui/testing'
import { until } from '../../ui/testing'
import MappingSettings from './MappingSettings.vue'
import {
  CalibrationService,
  button,
  cameraConfig,
  dialog,
  job,
  notices,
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

/** The section, shown once the mapping's record is read. */
async function show(parts: CalibrationParts = {}) {
  const service = new CalibrationService(parts)
  const m = mountWith(service, MappingSettings)
  mounted.push(m)
  await until(() => {
    expect(text(m.root)).toContain('How the stage moves the image')
    expect(text(m.root)).not.toContain('Reading what was measured')
  })
  return { service, m }
}

/** Each fact the section lists: its term, then what it says. */
const facts = (m: Mounted) =>
  Object.fromEntries(
    m.all('dl.facts > dt').map((term) => [text(term), text(term.nextElementSibling)]),
  )

describe('Settings › Camera–stage mapping', () => {
  it('shows the mapping the server measured', async () => {
    const { m } = await show()
    expect(text(m.root)).toContain('Calibrated with 1,600 × 1,200 pixel frames, at')
    const cells = m.all('table td.number').map(text)
    expect(cells).toEqual(['−0.2400', '0.0000', '0.0000', '−0.2422'])
    const said = facts(m)
    expect(said['The field of view']).toBe('384.0 × 290.7 µm, 1,229 × 930 steps')
    expect(said['A pixel']).toBe('0.2411 µm on the stage, 0.77 steps')
    expect(said['The fit']).toBe('37 of 40 moves kept, which stray from it by 1.7 %.')
    expect(said['Along x']).toContain('3 left out, taking up the stage’s play')
    expect(m.all('.left-out li').map(text)).toHaveLength(3)
  })

  it('says it isn’t calibrated, and blocks the check, where nothing is kept', async () => {
    const { m } = await show({ records: {} })
    expect(text(m.root)).toContain('It isn’t calibrated yet.')
    expect(text(m.root)).toContain('Calibrate first: the check moves as the mapping says.')
    for (const way of ['Left', 'Right', 'Up', 'Down']) expect(button(way).disabled).toBe(true)
  })

  it('calibrates after its question, says what it found, and reads the mapping again', async () => {
    const { service, m } = await show({ records: {} })
    button('Calibrate').click()
    const asked = await until(() => dialog('Calibrate'))
    expect(text(asked)).toContain('Put a sample with plenty of detail under the objective')
    button('Calibrate', asked).click()
    const going = await service.started('camera_stage_mapping')
    service.kept['calibration.camera_stage_mapping'] =
      records()['calibration.camera_stage_mapping']!
    going.end('completed', job('Mapped the camera to the stage: a pixel is 0.2411 µm on it'))
    await until(() =>
      expect(notices(m.root)).toContain(
        'The camera–stage mapping is calibrated Mapped the camera to the stage: a pixel is 0.2411 µm on it',
      ),
    )
    await until(() => expect(m.all('table td.number')).toHaveLength(4))
    expect(button('Right').disabled).toBe(false)
  })

  it('moves the stage as the mapping says, for the image to follow a quarter of the view', async () => {
    const { service, m } = await show()
    button('Right').click()
    const move = await service.started('stage', 'move_relative')
    const by = move.input as { x: number; y: number }
    expect(by.x).toBeCloseTo(-96.0, 1)
    expect(Math.abs(by.y)).toBeLessThan(0.1)
    move.end('completed')
    await until(() =>
      expect(text(m.root)).toContain(
        'Moved the stage −96.0 µm along x and 0.0 µm along y: the image should have moved a quarter of the view right.',
      ),
    )
    button('Down').click()
    const down = await service.started('stage', 'move_relative', 1)
    expect((down.input as { y: number }).y).toBeCloseTo(-72.7, 1)
  })

  it('says the check couldn’t move while the microscope is busy', async () => {
    const { service, m } = await show()
    service.answer('stage', 'move_relative', () =>
      problem(409, 'Conflict', 'busy: the instrument is held by `autofocus`'),
    )
    button('Left').click()
    await until(() =>
      expect(notices(m.root)).toContain(
        'The microscope is busy The instrument is held by `autofocus`',
      ),
    )
  })

  it('follows the camera’s binning, and takes a mapping of another format as stale', async () => {
    const binned = await show({ config: cameraConfig({ binning: { x: 2, y: 2 } }) })
    await until(() => expect(button('Up').disabled).toBe(false))
    expect(text(binned.m.root)).not.toContain('Measured with another setup')
    binned.m.unmount()
    mounted.splice(mounted.indexOf(binned.m), 1)
    const { m } = await show({
      config: cameraConfig({ format: { kind: 'bayer8', pattern: 'RGGB' } }),
    })
    await until(() =>
      expect(text(m.root)).toContain('It was measured with its format bayer16 RGGB of 12 bits.'),
    )
  })

  it('blocks the check once the camera tells of another format', async () => {
    const { service, m } = await show()
    await until(() => expect(button('Up').disabled).toBe(false))
    await service.configure({ format: { kind: 'bayer8', pattern: 'RGGB' } })
    await until(() => expect(button('Up').disabled).toBe(true))
    expect(text(m.root)).toContain('It was measured with its format bayer16 RGGB of 12 bits.')
  })

  it('says a mapping of another setup is stale, and blocks the check', async () => {
    const { m } = await show({ mode: 2 })
    await until(() => expect(text(m.root)).toContain('Measured with another setup'))
    expect(text(m.root)).toContain('It was measured with its mode full.')
    expect(button('Up').disabled).toBe(true)
    expect(text(m.root)).toContain('Calibrate again first: the mapping is of another setup.')
  })
})
