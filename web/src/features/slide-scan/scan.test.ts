// The Slide Scan tab's reading of a scan (P4.07), after microscope's `web/src/scan/scan.ts`: the
// scan workflows offered and the one chosen; a run's log read, its progress, its dataset, what it
// took and how it ended; its images taken; its job's output; its mosaic's outline; and the words
// said of it. The lines and jobs are those of four runs on the simulators (testing.ts).
import { describe, expect, it } from 'vitest'
import {
  HISTO as HISTO_ID,
  chosenOf,
  clock,
  counted,
  endOf,
  holderOf,
  imagesOf,
  lineOf,
  madeOf,
  outputOf,
  readLog,
  readOutline,
  saidOf,
  scansOf,
  sentence,
  stitchedOf,
  stitchingSaid,
  takenOf,
  type ScanJob,
} from './scan'
import { readStatus } from '../status'
import {
  CANCELLED,
  DONE,
  FOUR_TILES,
  HISTO,
  WORKFLOWS,
  Z_STACK,
  doneJob,
  logOf,
  scanJob,
  statusWith,
  zStackJob,
} from './testing'

const all = () => true

describe('the scans offered', () => {
  it('are the workflows in `scan` whose Thing is served, by name, an extension’s among them', () => {
    const served = new Set(['histo_scan_workflow', 'snake_workflow', 'z_stack', 'spiral_scan'])
    const scans = scansOf(WORKFLOWS, (id) => served.has(id))
    expect(scans.map((scan) => [scan.name, scan.by])).toEqual([
      ['Histo scan', 'tetera.wf-scan'],
      ['Snake scan', 'tetera.wf-scan'],
      ['Spiral scan', 'org.tetera.samples.spiral-scan'],
      ['Z-stack', 'tetera.wf-autofocus'],
    ])
    expect(scans[0]?.blurb).toMatch(/^Scans a tissue section/)
  })

  it('leave out every other category, and whatever isn’t a workflow', () => {
    const scans = scansOf(
      [
        ...WORKFLOWS,
        null,
        7,
        { id: 'odd', category: 'scan' },
        { id: 3, name: 'x', category: 'scan' },
      ],
      all,
    )
    expect(scans.map((scan) => scan.id)).toEqual([
      'histo_scan_workflow',
      'raster_workflow',
      'positions_workflow',
      'smart_stack',
      'snake_workflow',
      'spiral_scan',
      'z_stack',
    ])
    expect(scansOf(undefined, all)).toEqual([])
    expect(scansOf({ workflows: WORKFLOWS }, all)).toEqual([])
  })

  it('choose the one wanted, else the histo scan, else the first', () => {
    const scans = scansOf(WORKFLOWS, all)
    expect(chosenOf(scans, 'z_stack')).toBe('z_stack')
    expect(chosenOf(scans, 'stitch')).toBe(HISTO_ID)
    expect(chosenOf(scans, undefined)).toBe(HISTO_ID)
    const noHisto = scans.filter((scan) => scan.id !== HISTO_ID)
    expect(chosenOf(noHisto, undefined)).toBe('raster_workflow')
    expect(chosenOf([], 'z_stack')).toBeUndefined()
  })
})

describe('a line of progress', () => {
  it('is read as `progress_line` says it: how far, its phase, its count and its words', () => {
    expect(
      saidOf('25%, moving, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken'),
    ).toEqual({
      fraction: 0.25,
      phase: 'moving',
      done: 1,
      total: 4,
      message: 'Site 2 of 4, at (249.579, 0.004) µm: 1 image taken',
    })
    expect(saidOf('imaging, 1 done: Site 2, at (0.004, -188.924) µm: 1 image taken')).toMatchObject(
      { fraction: undefined, phase: 'imaging', done: 1, total: undefined },
    )
    expect(saidOf('returning: Taking the stage back')).toMatchObject({
      phase: 'returning',
      message: 'Taking the stage back',
    })
    expect(saidOf('42%, drawing: Drawing the mosaic: row 64 of 1988')).toMatchObject({
      fraction: 0.42,
      phase: 'drawing',
      done: undefined,
      message: 'Drawing the mosaic: row 64 of 1988',
    })
    expect(saidOf('0%: Attempt 1: plane 1 at -18.0 µm')).toEqual({
      fraction: 0,
      phase: undefined,
      done: undefined,
      total: undefined,
      message: 'Attempt 1: plane 1 at -18.0 µm',
    })
    expect(saidOf('11%, 1 of 9: Plane 2 of 9 at -6.00 µm')).toMatchObject({
      fraction: 0.11,
      phase: undefined,
      done: 1,
      total: 9,
    })
    expect(saidOf('0 of 12: Frame 1 of 12')).toMatchObject({ done: 0, total: 12 })
    expect(saidOf('moving')).toMatchObject({ phase: 'moving', message: '' })
  })

  it('isn’t a workflow’s own line, nor the job’s, nor a sentence', () => {
    for (const line of [
      ...logOf(DONE.end).filter((one) => one.message.includes(' job=')),
      ...logOf(DONE.log.slice(0, 2)),
    ]) {
      expect(saidOf(line.message), line.message).toBeUndefined()
    }
    expect(saidOf('it made dataset 01a2d2a1-8199-7181-a3a0-f2ed0d69d45c')).toBeUndefined()
    expect(saidOf('it attached artifact 01a2d2a1-830e-7681-be2d-7ededf78dba5')).toBeUndefined()
    expect(saidOf(CANCELLED.end[0][0])).toBeUndefined()
    expect(saidOf(CANCELLED.end[1][0])).toBeUndefined()
    expect(saidOf('Invocation 02826d4c-9520-4d53-b053-313e1a89fa77 was cancelled.')).toBeUndefined()
    expect(saidOf('the smart stack from 0.0 µm: 1 attempt, 13 planes, in focus at 0.354 µm')).toBe(
      undefined,
    )
    // A workflow's own words, though they read as progress would.
    const own = `moving: 2 of 4 fields left job=${DONE.job} workflow=snake_workflow`
    expect(saidOf(own)).toBeUndefined()
  })
})

describe('a run’s log', () => {
  it('tells its job, its start and its dataset, the first it made, not its stitched image', () => {
    const told = readLog(logOf([...DONE.log, ...DONE.first, ...DONE.end]))
    expect(told.job).toBe(DONE.job)
    expect(told.started).toBe(true)
    expect(told.startedAt).toBe('2027-01-01T19:02:02.140191Z')
    expect(told.dataset).toBe(DONE.dataset)
  })

  it('says where it is among its sites, and what a smart stack says within one', () => {
    const told = readLog(logOf([...DONE.log, ...DONE.first]))
    expect(told.sites).toEqual({
      phase: 'imaging',
      images: 1,
      planned: 4,
      site: 2,
      sites: 4,
      message: 'Site 2 of 4, at (249.579, 0.004) µm: 1 image taken',
    })
    expect(told.latest?.fraction).toBe(0.25)
    expect(told.doing).toBe(
      'Site 2 of 4, at (249.579, 0.004) µm: 1 image taken: Attempt 1: plane 3 at -13.7 µm',
    )
    expect(told.ending).toBeUndefined()
  })

  it('says its way back and its stitching, as its phases, keeping its last site', () => {
    const told = readLog(logOf([...DONE.log, ...DONE.first, ...DONE.end]))
    expect(told.ending).toBe('drawing')
    expect(told.latest).toMatchObject({ fraction: 1, phase: 'drawing' })
    expect(told.doing).toBe('Drawing the mosaic: row 1988 of 1988')
    expect(told.sites).toMatchObject({ images: 3, planned: 4, site: 4 })
    expect(told.returned).toBe(true)
    expect(told.took).toBeUndefined()
  })

  it('waits its turn before its job starts', () => {
    const told = readLog(logOf(DONE.log.slice(0, 1)))
    expect(told).toMatchObject({ job: DONE.job, started: false, doing: undefined })
  })

  it('keeps what its first lines told once they have gone from a long run’s record', () => {
    const before = readLog(logOf([...DONE.log, ...DONE.first]))
    const told = readLog(logOf(DONE.end), before)
    expect(told.job).toBe(DONE.job)
    expect(told.startedAt).toBe('2027-01-01T19:02:02.140191Z')
    // Its first dataset, as before told it, though its stitched image is the only one read now.
    expect(told.dataset).toBe(DONE.dataset)
    expect(readLog(logOf(DONE.end)).dataset).toBe(DONE.stitched)
  })

  it('says what a cancelled scan took, and that the stage went back', () => {
    const told = readLog(logOf([...CANCELLED.log, ...CANCELLED.end]))
    expect(told.took).toEqual({ images: 1, sites: 1, time: '9.4 s' })
    expect(told.returned).toBe(true)
    expect(told.dataset).toBe(CANCELLED.dataset)
    expect(readLog(logOf(CANCELLED.log)).returned).toBe(false)
  })

  it('counts a spiral’s images of none planned', () => {
    expect(readLog(logOf(HISTO)).sites).toMatchObject({ images: 1, planned: undefined, site: 2 })
  })

  it('reads a stack’s planes, which it counts with no phase', () => {
    const told = readLog(logOf(Z_STACK.log))
    expect(told.sites).toBeUndefined()
    expect(told.latest).toMatchObject({ fraction: 0.22, done: 2, total: 9 })
    expect(told.doing).toBe('Plane 3 of 9 at -4.00 µm')
    expect(told.dataset).toBe(Z_STACK.dataset)
  })
})

describe('the images taken', () => {
  it('are the more of its progress’s and its dataset’s, as a site says its images as it begins', () => {
    const told = readLog(logOf([...DONE.log, ...DONE.first]))
    expect(imagesOf(told, undefined, undefined)).toEqual({ taken: 1, planned: 4 })
    expect(imagesOf(told, { frames: 2, planned: 4 }, undefined)).toEqual({ taken: 2, planned: 4 })
    expect(imagesOf(told, { frames: 0 }, undefined)).toEqual({ taken: 1, planned: 4 })
  })

  it('are its job’s count once it has ended', () => {
    const told = readLog(logOf([...DONE.log, ...DONE.first, ...DONE.end]))
    expect(imagesOf(told, { frames: 3, planned: 4 }, outputOf(doneJob()))).toEqual({
      taken: 4,
      planned: 4,
    })
  })

  it('are a stack’s planes, and its dataset’s frames where nothing counts them', () => {
    expect(imagesOf(readLog(logOf(Z_STACK.log)), { frames: 2 }, undefined)).toEqual({
      taken: 2,
      planned: 9,
    })
    expect(imagesOf(readLog([]), { frames: 5, planned: 7 }, undefined)).toEqual({
      taken: 5,
      planned: 7,
    })
    expect(imagesOf(readLog([]), undefined, undefined)).toEqual({
      taken: undefined,
      planned: undefined,
    })
  })
})

describe('a scan’s job', () => {
  it('says what it took and its stitched image', () => {
    const output = outputOf(doneJob())
    expect(output).toMatchObject({ dataset: DONE.dataset, images: 4, sites: 4, glass: 0 })
    expect(stitchedOf(output)).toBe(DONE.stitched)
    expect(madeOf(doneJob())).toBe(DONE.dataset)
  })

  it('isn’t a scan’s output where a workflow says other things', () => {
    expect(outputOf(zStackJob())).toBeUndefined()
    expect(madeOf(zStackJob())).toBe(Z_STACK.dataset)
    expect(outputOf(undefined)).toBeUndefined()
    const odd = { result: { output: { ...outputOf(doneJob()), stitching: { outcome: 'odd' } } } }
    expect(outputOf(odd as unknown as ScanJob)).toBeUndefined()
  })

  it('says how its stitching went, in words', () => {
    const output = outputOf(doneJob())!
    expect(stitchingSaid(output)).toBe(`${DONE.stitchedSummary}.`)
    const as = (stitching: unknown) =>
      stitchingSaid({ ...output, stitching } as Parameters<typeof stitchingSaid>[0])
    expect(as({ outcome: 'not_asked' })).toMatch(/^It wasn’t stitched, as its settings asked/)
    expect(as({ outcome: 'nothing_taken' })).toBeUndefined()
    expect(as({ outcome: 'skipped', why: 'no `stitch` workflow is registered' })).toBe(
      'It wasn’t stitched: No `stitch` workflow is registered.',
    )
    expect(as({ outcome: 'failed', why: 'too few tiles overlap' })).toMatch(
      /^Its stitching failed: Too few tiles overlap\. /,
    )
    expect(stitchingSaid(undefined)).toBeUndefined()
  })
})

describe('a scan’s end', () => {
  it('says what it did, in the workflow’s words', () => {
    expect(endOf({ job: doneJob() })).toEqual({
      ending: 'done',
      title: 'The scan is done',
      text: `${DONE.summary}.`,
    })
  })

  it('says a refusal as the workflow does, as it didn’t start', () => {
    const message =
      'invalid_argument: there is no background for Tetera simulated camera as it is set now, to tell glass from sample: measure the background first'
    expect(endOf({ failure: { kind: 'refused', message } })).toEqual({
      ending: 'refused',
      title: 'The scan didn’t start',
      text: 'There is no background for Tetera simulated camera as it is set now, to tell glass from sample: measure the background first.',
    })
  })

  it('says what a cancelled scan kept, and that the stage went back', () => {
    const told = readLog(logOf([...CANCELLED.log, ...CANCELLED.end]))
    const failure = { kind: 'cancelled', message: 'the action was cancelled' } as const
    expect(endOf({ failure, frames: 1, took: told.took, returned: told.returned })).toEqual({
      ending: 'cancelled',
      title: 'The scan was cancelled',
      text: 'It kept 1 image, from 1 site, in 9.4 s. The stage went back to where the scan began.',
    })
    // Its dataset's frames, where its log doesn't say; the stage only where it does.
    expect(endOf({ failure, frames: 3 }).text).toBe('It kept 3 images.')
    expect(endOf({ failure }).text).toBe('It was cancelled before its first image.')
  })

  it('says why a scan failed, then what it kept', () => {
    const message =
      'hardware: the scan took 3 images at 3 sites in 12.3 s, kept incomplete as dataset 01a2d2a1-8199-7181-a3a0-f2ed0d69d45c: the camera stopped sending frames'
    expect(takenOf(message)).toEqual({ images: 3, sites: 3, time: '12.3 s' })
    expect(endOf({ failure: { kind: 'failed', message }, frames: 3 })).toEqual({
      ending: 'failed',
      title: 'The scan failed',
      text: 'The camera stopped sending frames. It kept 3 images, from 3 sites, in 12.3 s.',
    })
    expect(endOf({ failure: { kind: 'failed', message: 'internal: it broke' } }).text).toBe(
      'It broke.',
    )
  })

  it('says the microscope was busy', () => {
    expect(endOf({ failure: { kind: 'busy', message: 'busy: the instrument is in use' } })).toEqual(
      {
        ending: 'busy',
        title: 'The microscope is busy',
        text: 'The instrument is in use.',
      },
    )
  })
})

describe('a mosaic’s outline', () => {
  it('is its tiles in the drawing’s pixels, each with its site', () => {
    const outline = readOutline(FOUR_TILES)
    expect(outline).toMatchObject({ frames: 4, width: 1023, height: 767, finished: true })
    expect(outline?.tiles.map((tile) => [tile.frame, tile.site, tile.width])).toEqual([
      [0, 0, 620],
      [1, 1, 620],
      [2, 2, 620],
      [3, 3, 620],
    ])
  })

  it('isn’t one where its tiles aren’t', () => {
    expect(readOutline({ ...FOUR_TILES, tiles: [{ frame: 0 }] })).toBeUndefined()
    expect(readOutline({ ...FOUR_TILES, frames: '4' })).toBeUndefined()
    expect(readOutline(null)).toBeUndefined()
    const siteless = readOutline({ ...FOUR_TILES, tiles: [{ ...FOUR_TILES.tiles[0], site: null }] })
    expect(siteless?.tiles[0]?.site).toBeUndefined()
  })
})

describe('what holds the instrument', () => {
  it('is the job that holds its lock, else a job that runs, else nothing', () => {
    expect(holderOf(readStatus(statusWith({ holder: 'Sequence' })))).toBe('Sequence')
    // A move, outside any job, holds it for a moment: a scan's job waits its turn.
    expect(holderOf(readStatus(statusWith({ moving: true })))).toBeUndefined()
    expect(holderOf(readStatus(statusWith({ jobs: [scanJob(DONE.job)] })))).toBe('Snake scan')
    expect(holderOf(readStatus(statusWith()))).toBeUndefined()
    expect(holderOf(undefined)).toBeUndefined()
  })
})

describe('the words', () => {
  it('say times, counts and sentences as people read them', () => {
    expect(clock(30.778982)).toBe('0:00:31')
    expect(clock(3_725)).toBe('1:02:05')
    expect(clock(-2)).toBe('0:00:00')
    expect(counted(1, 'image')).toBe('1 image')
    expect(counted(1_200, 'image')).toBe('1,200 images')
    expect(sentence('cancelled: it stopped')).toBe('It stopped.')
    expect(sentence('Done!')).toBe('Done!')
  })

  it('leave out the names the server’s log gives a workflow’s own lines', () => {
    expect(lineOf(DONE.end[6][0])).toBe('The scan finished, taking 4 images at 4 sites in 30.8 s')
    expect(lineOf('returning: Taking the stage back')).toBe('returning: Taking the stage back')
  })
})
