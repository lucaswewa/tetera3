// A sequence's run as the Sequence tab reads it (P4.08), after microscope's
// `web/tests/unit/sequence/SequencePage.spec.ts`'s clock: the lines of two runs on the simulators
// read for their jobs, datasets, points and progress; points counted as the workflow counts them;
// the clocks and the words; the metadata and the job read; where a run stands; and its end said.
import { describe, expect, it } from 'vitest'
import {
  LOG_SHOWN,
  clock,
  endOf,
  holderOf,
  keptOf,
  lineOf,
  linesOf,
  outputOf,
  planOf,
  pointsOf,
  progressOf,
  readLog,
  readMetadata,
  sentence,
  spoken,
  standingOf,
  type SequenceJob,
} from './sequence'
import {
  CANCELLED,
  DONE,
  FOCUSED,
  detailsOf,
  doneJob,
  logOf,
  statusAt,
  CANCELLED_DATASET,
} from './testing'
import { readStatus } from '../status'

describe('a run’s log', () => {
  it('reads the sequence’s progress, and nothing else', () => {
    expect(progressOf('43%, waiting, 9 of 21: Waiting for point 9, at 4 min 30 s')).toEqual({
      fraction: 9 / 21,
      phase: 'waiting',
      taken: 9,
      expected: 21,
      message: 'Waiting for point 9, at 4 min 30 s',
    })
    expect(progressOf('0%, focusing, 0 of 21: Point 0: focusing')?.phase).toBe('focusing')
    // An autofocus's own, and the service's.
    expect(progressOf('55%: Sweeping finely about 0.5 µm')).toBeUndefined()
    expect(progressOf(`job ${DONE.job} started`)).toBeUndefined()
    expect(progressOf(`it made dataset ${DONE.dataset}`)).toBeUndefined()
  })

  it('tells a run that took its points: its job, its dataset, its points and its progress', () => {
    const told = readLog(logOf(DONE.log))
    expect(told).toEqual({
      job: DONE.job,
      started: true,
      startedAt: '2027-01-01T08:40:40.101999Z',
      dataset: DONE.dataset,
      points: 3,
      progress: {
        fraction: 2 / 3,
        phase: 'capturing',
        taken: 2,
        expected: 3,
        message: 'Point 2: taking its frame',
      },
      focusing: undefined,
    })
  })

  it('tells what its autofocus says while it focuses, and not once it has', () => {
    const focusing = readLog(logOf(CANCELLED.log))
    expect(focusing.progress?.message).toBe('Point 1: focusing')
    expect(focusing.focusing).toBe('Sweeping finely about 0.5 µm')
    expect(focusing.points).toBe(21)
    expect(focusing.dataset).toBe(CANCELLED.dataset)
    const capturing = readLog(logOf([...CANCELLED.log.slice(0, 7)]))
    expect(capturing.progress?.phase).toBe('capturing')
    expect(capturing.focusing).toBeUndefined()
    // Before its first frame, no dataset.
    expect(capturing.dataset).toBeUndefined()
  })

  it('tells a run waiting its turn, and one that has stopped', () => {
    const queued = readLog(logOf(DONE.log.slice(0, 1)))
    expect(queued).toMatchObject({ job: DONE.job, started: false, progress: undefined })
    expect(readLog([])).toMatchObject({ job: undefined, started: false })
    const stopped = readLog(logOf([...CANCELLED.log, ...CANCELLED.end]))
    expect(stopped.progress).toMatchObject({ phase: 'waiting', taken: 9, expected: 21 })
    expect(stopped.focusing).toBeUndefined()
  })

  it('keeps what its first lines told once they have gone from its log, as teta-wot keeps its last', () => {
    const early = readLog(logOf(CANCELLED.log))
    // Its first nine lines gone, the job queued and started, its first progress and its dataset,
    // and point 9 skipped since.
    const late = logOf([
      ...CANCELLED.log.slice(9),
      ['43%, waiting, 9 of 20: Waiting for point 10, at 5 min 00 s', '08:46:03.000000'],
    ])
    expect(readLog(late)).toMatchObject({
      job: undefined,
      startedAt: undefined,
      dataset: undefined,
    })
    expect(readLog(late).points).toBe(20)
    expect(readLog(late, early)).toEqual({
      job: CANCELLED.job,
      started: true,
      startedAt: early.startedAt,
      dataset: CANCELLED.dataset,
      points: 21,
      progress: {
        fraction: 9 / 20,
        phase: 'waiting',
        taken: 9,
        expected: 20,
        message: 'Waiting for point 10, at 5 min 00 s',
      },
      focusing: undefined,
    })
    expect(early.startedAt).toBe(`2027-01-01T${CANCELLED.log[1][1]}Z`)
  })

  it('reads a run whose workflow’s own lines are in its log, its plan before its start', () => {
    const told = readLog(logOf(FOCUSED.log))
    expect(told).toMatchObject({
      job: FOCUSED.job,
      started: true,
      startedAt: `2027-01-01T${FOCUSED.log[2][1]}Z`,
      dataset: FOCUSED.dataset,
      points: 2,
      focusing: undefined,
    })
    expect(told.progress?.message).toBe('Point 0: taking its frame')
  })

  it('shows the workflow’s own lines without the names the server’s log gives them', () => {
    const shown = FOCUSED.log.map(([message]) => lineOf(message))
    expect(shown).toContain(
      'A sequence of 2 points, every 1 s for 1 s, autofocused before each over 20 µm',
    )
    expect(shown).toContain('Skipped point 1: its interval passed while the work before it ran')
    expect(shown).toContain('Took 1 frame of its 2 points in 13.2 s, skipping point 1')
    expect(shown).toContain(
      'autofocus sweeping from 0.00 µm by the normalised variance: 3 coarse and 12 fine frames, rising 25.5 %; in focus at -0.00 µm',
    )
    expect(shown.filter((line) => line.includes(' workflow='))).toEqual([])
    // The service's own lines are as it said them, a job's name in them or not.
    expect(lineOf(FOCUSED.log[0][0])).toBe(FOCUSED.log[0][0])
    expect(lineOf(`job ${FOCUSED.job} started`)).toBe(`job ${FOCUSED.job} started`)
    expect(lineOf(`job=${FOCUSED.job} workflow=sequence was said`)).toBe(
      `job=${FOCUSED.job} workflow=sequence was said`,
    )
  })

  it('takes the points from its first progress, as none is skipped before its first frame', () => {
    const lines = logOf([
      ...DONE.log.slice(0, 3),
      ['50%, waiting, 2 of 4: Waiting for point 4, at 4 s', '08:40:44.000000'],
    ])
    const told = readLog(lines)
    expect(told.points).toBe(3)
    expect(told.progress?.expected).toBe(4)
  })

  it('shows the last lines of a long log, saying how many it leaves out', () => {
    const many = logOf(Array.from({ length: LOG_SHOWN + 3 }, (_, i) => [`line ${i}`, '08:40:40']))
    const shown = linesOf(many, LOG_SHOWN)
    expect(shown.before).toBe(3)
    expect(shown.lines).toHaveLength(LOG_SHOWN)
    expect(shown.lines[0]?.message).toBe('line 3')
    expect(linesOf(many.slice(0, 2), LOG_SHOWN)).toEqual({ lines: many.slice(0, 2), before: 0 })
  })
})

describe('the points', () => {
  it('are counted as the workflow counts them: its start, then each interval within', () => {
    expect(pointsOf(10, 60)).toBe(7)
    expect(pointsOf(10, 65)).toBe(7)
    expect(pointsOf(10, 5)).toBe(1)
    expect(pointsOf(10, 0)).toBe(1)
    // Tenths of a second, counted exactly, though neither is a float exactly.
    expect(pointsOf(0.1, 1)).toBe(11)
    expect(pointsOf(0.7, 2.1)).toBe(4)
    // The defaults, and the most a week at the shortest interval makes.
    expect(pointsOf(30, 600)).toBe(21)
    expect(pointsOf(0.5, 604_800)).toBe(1_209_601)
    expect(pointsOf(0, 10)).toBeUndefined()
    expect(pointsOf(Number.NaN, 10)).toBeUndefined()
  })

  it('are said as the form says them', () => {
    expect(planOf(30, 600)).toBe('21 frames, one every 30 s for 10 min 00 s')
    expect(planOf(1, 2)).toBe('3 frames, one every 1 s for 2 s')
    expect(planOf(10, 0)).toBe('1 frame, at its start')
    expect(planOf(0.5, 604_800)).toBe('1,209,601 frames, one every 0.5 s for 168 h 00 min')
    expect(planOf(undefined, 600)).toBeUndefined()
    expect(planOf(0, 600)).toBeUndefined()
  })
})

describe('the clocks and the words', () => {
  it('say a time run or left as h:mm:ss, to the nearest second, never below 0', () => {
    expect([3723, 59.6, -2].map(clock)).toEqual(['1:02:03', '0:01:00', '0:00:00'])
    expect(clock(7 * 24 * 3600)).toBe('168:00:00')
    expect(clock(Number.NaN)).toBe('0:00:00')
  })

  it('say a duration as the workflow does', () => {
    expect(spoken(0)).toBe('0 s')
    expect(spoken(12.34)).toBe('12.3 s')
    expect(spoken(59.96)).toBe('60 s')
    expect(spoken(60)).toBe('1 min 00 s')
    expect(spoken(245)).toBe('4 min 05 s')
    expect(spoken(7_380)).toBe('2 h 03 min')
  })

  it('make a sentence of the service’s words, without the kind of error it leads with', () => {
    expect(sentence('hardware: the camera stopped')).toBe('The camera stopped.')
    expect(sentence('Took 3 frames of its 3 points in 3.1 s, skipping none')).toBe(
      'Took 3 frames of its 3 points in 3.1 s, skipping none.',
    )
    expect(sentence('The action was cancelled.')).toBe('The action was cancelled.')
    expect(sentence('internal: ')).toBe('')
  })

  it('take what a sequence kept from its dataset’s reason', () => {
    expect(keptOf(CANCELLED.reason)).toBe(
      'The sequence kept 9 frames of its 21 points, skipping none, and ran 4 min 24 s.',
    )
    expect(
      keptOf(
        'the sequence kept 4 frames of its 21 points, skipping point 2, and ran 2 min 10 s: taking point 5’s frame: the camera stopped',
      ),
    ).toBe('The sequence kept 4 frames of its 21 points, skipping point 2, and ran 2 min 10 s.')
    expect(keptOf('busy: being written')).toBeUndefined()
    expect(keptOf(null)).toBeUndefined()
  })
})

describe('its dataset and its job', () => {
  it('reads a sequence’s metadata, as the workflow wrote it', () => {
    const details = detailsOf(CANCELLED_DATASET)
    expect(readMetadata(details.spec.metadata)).toEqual({
      points: 21,
      interval_ms: 30_000,
      last_ms: 600_000,
      started: CANCELLED.started,
    })
    expect(readMetadata({ points: 3, interval_ms: 1000, last_ms: 2000 })).toBeUndefined()
    expect(readMetadata({ points: 3, interval_ms: 1000, last_ms: 2000, started: 'soon' })).toBe(
      undefined,
    )
    expect(readMetadata(null)).toBeUndefined()
  })

  it('reads what its job says it took', () => {
    expect(outputOf(doneJob())).toEqual({
      dataset: DONE.dataset,
      frames: 3,
      points: 3,
      skipped: [],
      autofocus_failed: [],
      ran_ms: 3068.0733,
    })
    const job = doneJob()
    const without = { ...job, result: { ...job.result!, output: { frames: 3 } } } as SequenceJob
    expect(outputOf(without)).toBeUndefined()
    expect(outputOf(undefined)).toBeUndefined()
  })
})

describe('where a run stands', () => {
  const metadata = readMetadata(detailsOf(CANCELLED_DATASET).spec.metadata)
  const started = Date.parse(CANCELLED.started)

  it('says its points taken and skipped, and its times, by the service’s clock', () => {
    const told = readLog(logOf([...CANCELLED.log, ...CANCELLED.end.slice(0, 2)]))
    const now = started + 270_000
    expect(standingOf(told, metadata, now, started)).toEqual({
      points: 21,
      taken: 9,
      skipped: 0,
      ran: 270,
      left: 330,
    })
    // Past its last point's time, nothing is left.
    expect(standingOf(told, metadata, started + 700_000, started).left).toBe(0)
  })

  it('counts the points it skipped: those it no longer means to take', () => {
    const told = readLog(
      logOf([
        ...CANCELLED.log,
        ['52%, waiting, 10 of 19: Waiting for point 12, at 6 min 00 s', '08:47:00.000000'],
      ]),
    )
    expect(standingOf(told, metadata, undefined, undefined)).toMatchObject({
      points: 21,
      taken: 10,
      skipped: 2,
    })
  })

  it('says what it can before its dataset is read, and nothing it can’t', () => {
    const told = readLog(logOf(CANCELLED.log.slice(0, 5)))
    expect(standingOf(told, undefined, started + 5_000, started)).toEqual({
      points: 21,
      taken: 0,
      skipped: 0,
      ran: 5,
      left: undefined,
    })
    // Waiting its turn: its job alone is known.
    const waiting = readLog(logOf(CANCELLED.log.slice(0, 1)))
    expect(standingOf(waiting, undefined, undefined, undefined)).toEqual({
      points: undefined,
      taken: 0,
      skipped: undefined,
      ran: undefined,
      left: undefined,
    })
  })
})

describe('its end', () => {
  it('says what a run that took its points did, in its job’s words', () => {
    expect(endOf({ job: doneJob() })).toEqual({
      ending: 'done',
      title: 'The sequence is done',
      text: 'Took 3 frames of its 3 points in 3.1 s, skipping none.',
    })
  })

  it('says what a run cancelled kept, as its dataset says it once it has stopped', () => {
    const failure = { kind: 'cancelled', message: 'the action was cancelled' } as const
    expect(endOf({ failure, dataset: detailsOf(CANCELLED_DATASET).dataset })).toEqual({
      ending: 'cancelled',
      title: 'The sequence was cancelled',
      text: 'The sequence kept 9 frames of its 21 points, skipping none, and ran 4 min 24 s.',
    })
    const writing = detailsOf({ ...CANCELLED_DATASET, state: 'writing', reason: null }).dataset
    expect(endOf({ failure, dataset: writing }).text).toBe('It is keeping the frames it took…')
    expect(endOf({ failure }).text).toBe('It was cancelled before its first frame.')
    // A reason that doesn't say what it kept: its frames, counted.
    const bare = detailsOf({ ...CANCELLED_DATASET, reason: 'cancelled' }).dataset
    expect(endOf({ failure, dataset: bare }).text).toBe('It kept 9 frames.')
  })

  it('says why a run failed, and what it kept', () => {
    const message =
      'hardware: the sequence kept 4 frames of its 21 points, skipping none, and ran 2 min 10 s: taking point 4’s frame: the camera stopped'
    const dataset = detailsOf({
      ...CANCELLED_DATASET,
      frames: 4,
      reason: message.replace('hardware: ', ''),
    }).dataset
    expect(endOf({ failure: { kind: 'failed', message }, dataset })).toEqual({
      ending: 'failed',
      title: 'The sequence failed',
      text: 'Taking point 4’s frame: the camera stopped. The sequence kept 4 frames of its 21 points, skipping none, and ran 2 min 10 s.',
    })
    const refused =
      'invalid_argument: interval_s and duration_s: 1209601 points, more than the 100000 a sequence takes: make the interval longer or the duration shorter'
    expect(endOf({ failure: { kind: 'failed', message: refused } })).toEqual({
      ending: 'failed',
      title: 'The sequence failed',
      text: 'Interval_s and duration_s: 1209601 points, more than the 100000 a sequence takes: make the interval longer or the duration shorter.',
    })
    expect(endOf({ failure: { kind: 'busy', message: 'busy: the stage is moving' } })).toEqual({
      ending: 'busy',
      title: 'The microscope is busy',
      text: 'The stage is moving.',
    })
  })
})

describe('what holds the instrument', () => {
  it('is the job that holds the lock, else a job that runs, else nothing', () => {
    const at = '2027-01-01T08:40:00Z'
    expect(holderOf(readStatus(statusAt(at, { holder: 'Z-stack' })))).toBe('Z-stack')
    // A move holds the lock for a moment, outside any job: nothing the run must wait out.
    expect(holderOf(readStatus(statusAt(at, { moving: true })))).toBeUndefined()
    const running = {
      id: DONE.job,
      kind: 'scan',
      title: 'Scan',
      owner: 'app',
      state: 'running',
      submitted: at,
    }
    expect(holderOf(readStatus(statusAt(at, { jobs: [running] })))).toBe('Scan')
    expect(holderOf(readStatus(statusAt(at)))).toBeUndefined()
    expect(holderOf(undefined)).toBeUndefined()
  })
})
