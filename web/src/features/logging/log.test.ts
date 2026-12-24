// The log as the Logging tab keeps and shows it (P1.21), after microscope's tests of its
// `log.ts` and Tetera's of its own: the records in groups, an invocation's together and each run
// from one target outside them; each group's most severe level; where a gap begins; the records
// kept in the order of their numbers, each once, the oldest let go past the most kept; and sizes
// and times for people.
import { describe, expect, it } from 'vitest'
import {
  KEPT,
  LEVELS,
  LEVEL_WORDS,
  LogBook,
  atLeast,
  groupEntries,
  highest,
  isLevel,
  leavesGap,
  recordTime,
  sizeOf,
  type Entry,
  type Level,
} from './log'

/** An invocation: its ID, and its Thing and action where they are known. */
type Invocation = readonly [id: string, thing?: string, action?: string]

const autofocus: Invocation = ['a1', 'autofocus', 'fast_autofocus']
const sequence: Invocation = ['b2', 'sequence', 'run_sequence']
const unnamed: Invocation = ['c3']

/** Record `seq`, logged `seq` seconds into 23 December 2026. */
function record(
  seq: number,
  level: Level,
  target: string,
  message: string,
  [invocation, thing, action]: Partial<Invocation> = [],
): Entry {
  return {
    seq,
    time: new Date(Date.UTC(2026, 11, 23, 0, 0, seq)).toISOString(),
    level,
    target,
    message,
    ...(invocation === undefined ? {} : { invocation }),
    ...(thing === undefined ? {} : { thing }),
    ...(action === undefined ? {} : { action }),
  }
}

/** A server's log, the oldest first: its start, two invocations, the camera between them. */
const LOG: Entry[] = [
  record(1, 'info', 'tetera_server', 'the configuration is C:\\ProgramData\\Tetera\\tetera.toml'),
  record(2, 'info', 'tetera_server::assembly', 'serving 9 Things on http://127.0.0.1:5000'),
  record(3, 'debug', 'tetera_sim_camera', 'streaming started'),
  record(4, 'debug', 'tetera_sim_camera', 'frame 1 encoded'),
  record(5, 'info', 'tetera_autofocus', 'sweeping 400 steps', autofocus),
  record(6, 'debug', 'tetera_sim_camera', 'frame 2 encoded'),
  record(7, 'warn', 'tetera_autofocus', 'no clear peak', autofocus),
  record(8, 'info', 'teta_wot::things', 'running run_sequence', sequence),
  record(9, 'warn', 'tetera_sequence', 'skipped 4 time points', sequence),
  record(10, 'error', 'teta_wot::things', 'the captures can’t be saved', sequence),
  record(11, 'info', 'teta_wot::things', 'the lock was busy: it didn’t run', unnamed),
  record(12, 'info', 'tetera_server::assembly', 'stopping'),
]

const shape = (entries: readonly Entry[]) =>
  groupEntries(entries).map((group) => [group.title, group.entries.map((one) => one.seq)])

describe('the log’s groups', () => {
  it('are an invocation’s records, and each run from one target outside them', () => {
    expect(shape(LOG)).toEqual([
      ['tetera_server', [1]],
      ['tetera_server::assembly', [2]],
      ['tetera_sim_camera', [3, 4]],
      // An invocation's records, whatever came between them.
      ['autofocus.fast_autofocus', [5, 7]],
      // Another run from the camera: a record of the invocation came between.
      ['tetera_sim_camera', [6]],
      ['sequence.run_sequence', [8, 9, 10]],
      ['Invocation c3', [11]],
      ['tetera_server::assembly', [12]],
    ])
    const groups = groupEntries(LOG)
    expect(new Set(groups.map((group) => group.key)).size).toBe(groups.length)
    expect(groups.map((group) => group.key)).toEqual([
      '#1',
      '#2',
      '#3',
      'a1',
      '#6',
      'b2',
      'c3',
      '#12',
    ])
    expect(groups.map((group) => group.invocation ?? '-').join(' ')).toBe('- - - a1 - b2 c3 -')
  })

  it('are of the records shown: at a level, the runs between come together', () => {
    const atInfo = LOG.filter((one) => atLeast(one.level, 'info'))
    expect(shape(atInfo)).toEqual([
      ['tetera_server', [1]],
      ['tetera_server::assembly', [2]],
      ['autofocus.fast_autofocus', [5, 7]],
      ['sequence.run_sequence', [8, 9, 10]],
      ['Invocation c3', [11]],
      ['tetera_server::assembly', [12]],
    ])
    const atWarning = LOG.filter((one) => atLeast(one.level, 'warn'))
    expect(shape(atWarning)).toEqual([
      ['autofocus.fast_autofocus', [7]],
      ['sequence.run_sequence', [9, 10]],
    ])
    expect(shape([])).toEqual([])
  })

  it('are named by the first record that says the invocation’s Thing and action', () => {
    const late = [
      record(1, 'info', 'teta_wot::things', 'begun', ['d4']),
      record(2, 'info', 'tetera_stage', 'moved', ['d4', 'stage', 'move']),
      record(3, 'info', 'tetera_stage', 'moved again', ['d4', 'stage', 'other']),
    ]
    expect(shape(late)).toEqual([['stage.move', [1, 2, 3]]])
  })

  it('each have their most severe level', () => {
    const levels = groupEntries(LOG).map(highest)
    expect(levels).toEqual(['info', 'info', 'debug', 'warn', 'debug', 'error', 'info', 'info'])
  })
})

describe('the levels', () => {
  it('are the server’s, the least severe first, each with its word', () => {
    expect(LEVELS).toEqual(['trace', 'debug', 'info', 'warn', 'error'])
    expect(LEVELS.map((one) => LEVEL_WORDS[one])).toEqual([
      'Trace',
      'Debug',
      'Info',
      'Warning',
      'Error',
    ])
    expect(atLeast('warn', 'info')).toBe(true)
    expect(atLeast('info', 'info')).toBe(true)
    expect(atLeast('debug', 'info')).toBe(false)
    expect(LEVELS.every(isLevel)).toBe(true)
    expect(isLevel('critical')).toBe(false)
    expect(isLevel(undefined)).toBe(false)
  })
})

it('finds a gap: a record that skips one after the last accounted for, once that is known', () => {
  expect(leavesGap(undefined, 9)).toBe(false)
  expect(leavesGap(5, 6)).toBe(false)
  expect(leavesGap(5, 7)).toBe(true)
  expect(leavesGap(5, 5)).toBe(false)
  expect(leavesGap(5, 2)).toBe(false)
})

describe('the records kept', () => {
  const entry = (seq: number) => record(seq, 'info', 'tetera_server', `record ${seq}`)
  const seqs = (book: LogBook) => book.entries.map((one) => one.seq)

  it('are in the order of their numbers, each once, however they come', () => {
    const book = new LogBook()
    expect([book.first, book.last, book.size]).toEqual([undefined, undefined, 0])
    expect(book.add([entry(3), entry(5)])).toBe(2)
    expect(book.add([entry(4), entry(1), entry(5), entry(3), entry(9)])).toBe(3)
    expect(seqs(book)).toEqual([1, 3, 4, 5, 9])
    expect([book.first, book.last, book.size]).toEqual([1, 9, 5])
    expect(book.add([entry(2), entry(2)])).toBe(1)
    expect(seqs(book)).toEqual([1, 2, 3, 4, 5, 9])
  })

  it('are at most as many as it keeps, the oldest let go, and say so', () => {
    const book = new LogBook(3)
    book.add([entry(1), entry(2), entry(3)])
    expect([book.full, book.trimmed]).toEqual([true, false])
    book.add([entry(4), entry(5)])
    expect(seqs(book)).toEqual([3, 4, 5])
    expect(book.trimmed).toBe(true)
    book.clear()
    expect([seqs(book), book.full, book.trimmed]).toEqual([[], false, false])
  })

  it('are twenty thousand at most, by default, taken a record at a time', () => {
    const book = new LogBook()
    expect(book.most).toBe(KEPT)
    expect(KEPT).toBe(20_000)
    for (let seq = 1; seq <= KEPT + 500; seq += 1) book.add([entry(seq)])
    expect(book.size).toBe(KEPT)
    expect(book.first).toBe(501)
    // One missed, put in its place among them.
    book.add([entry(10_000.5)])
    expect(book.entries[9_499]?.seq).toBe(10_000.5)
    expect(book.first).toBe(502)
    expect(book.size).toBe(KEPT)
  })
})

describe('for people', () => {
  it('a size is in bytes, KB, MB or GB, of 1,024 each', () => {
    expect(sizeOf(0)).toBe('0 bytes')
    expect(sizeOf(1)).toBe('1 byte')
    expect(sizeOf(1023)).toBe(`${(1023).toLocaleString()} bytes`)
    expect(sizeOf(24_576)).toBe('24 KB')
    expect(sizeOf(1_572_864)).toBe(`${(1.5).toLocaleString()} MB`)
    expect(sizeOf(8_589_934_592)).toBe('8 GB')
  })

  it('a record’s time is on the reader’s clock, or as given if it isn’t one', () => {
    expect(recordTime('2026-12-23T09:05:07Z', { timeZone: 'UTC' })).toBe(
      new Intl.DateTimeFormat(undefined, { timeStyle: 'medium', timeZone: 'UTC' }).format(
        new Date(Date.UTC(2026, 11, 23, 9, 5, 7)),
      ),
    )
    expect(recordTime('soon')).toBe('soon')
  })
})
