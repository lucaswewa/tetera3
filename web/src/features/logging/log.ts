// The log as the Logging tab keeps and shows it (P1.21), after microscope's
// `web/src/logging/log.ts` and Tetera's `web/src/features/logging/log.ts`: P1.18's records, each
// numbered in the order the server made them; their levels, and the words for them; the records
// kept, in the order of their numbers, each once, at most `KEPT`; where a gap in the tail begins;
// and the records in groups of related ones: an invocation's records make one group, and each run
// of consecutive records from the same target, outside any invocation, makes another. Pure, so it
// is tested without a page.
import type { DataOf, InputOf, OutputOf, ValueOf } from '../../api'

/** A record of the log, as `search` and the `record` event give it. */
export type Entry = DataOf<'logs', 'record'>

/** How severe a record is. */
export type Level = Entry['level']

/** The ring the server keeps its newest records in. */
export type Ring = ValueOf<'logs', 'ring'>

/** One of the log's files, to download. */
export type LogFile = ValueOf<'logs', 'files'>[number]

/** What `search` is asked. */
export type Query = InputOf<'logs', 'search'>

/** A page of the log, as `search` answers. */
export type LogPage = OutputOf<'logs', 'search'>

/** The levels, the least severe first. */
export const LEVELS = [
  'trace',
  'debug',
  'info',
  'warn',
  'error',
] as const satisfies readonly Level[]

/** Each level's word. */
export const LEVEL_WORDS: Readonly<Record<Level, string>> = {
  trace: 'Trace',
  debug: 'Debug',
  info: 'Info',
  warn: 'Warning',
  error: 'Error',
}

/** The least level the tab shows until another is chosen. */
export const FIRST_LEVEL: Level = 'info'

/** The most records the tab keeps: past it, the oldest are let go. */
export const KEPT = 20_000

/** The records a search asks for at a time, the most it gives. */
export const PAGE = 1_000

/** The groups to a page. */
export const PER_PAGE = 10

/** Whether `level` is `least` or more severe. */
export const atLeast = (level: Level, least: Level): boolean =>
  LEVELS.indexOf(level) >= LEVELS.indexOf(least)

/** Whether `value` is one of the levels. */
export const isLevel = (value: unknown): value is Level =>
  typeof value === 'string' && (LEVELS as readonly string[]).includes(value)

/** Related records, the oldest first. */
export interface LogGroup {
  /** Unique in the log: the invocation's ID, or `#` and the first record's number. */
  readonly key: string
  /** The invocation they were logged in, if they were. */
  readonly invocation: string | undefined
  /** The invocation's Thing and action, or its ID where none says them, or the target. */
  readonly title: string
  readonly entries: readonly Entry[]
}

/** `entries`, the oldest first, in groups, ordered by their first records. */
export function groupEntries(entries: readonly Entry[]): LogGroup[] {
  interface Growing {
    key: string
    invocation: string | undefined
    title: string
    named: boolean
    entries: Entry[]
  }
  const groups: Growing[] = []
  const invocations = new Map<string, Growing>()
  let previous: Growing | undefined
  for (const entry of entries) {
    const id = entry.invocation ?? undefined
    let group =
      id !== undefined
        ? invocations.get(id)
        : previous?.invocation === undefined && previous?.entries[0]?.target === entry.target
          ? previous
          : undefined
    if (group === undefined) {
      group = {
        key: id ?? `#${entry.seq}`,
        invocation: id,
        title: id === undefined ? entry.target : `Invocation ${id}`,
        named: false,
        entries: [],
      }
      if (id !== undefined) invocations.set(id, group)
      groups.push(group)
    }
    // The first record that says the invocation's Thing and action names it.
    if (id !== undefined && !group.named && entry.thing != null && entry.action != null) {
      group.title = `${entry.thing}.${entry.action}`
      group.named = true
    }
    group.entries.push(entry)
    previous = group
  }
  return groups.map(({ key, invocation, title, entries: theirs }) => ({
    key,
    invocation,
    title,
    entries: theirs,
  }))
}

/** The most severe level among `group`'s records. */
export function highest(group: LogGroup): Level {
  let most: Level = 'trace'
  for (const entry of group.entries) if (atLeast(entry.level, most)) most = entry.level
  return most
}

/**
 * Whether record `seq`, heard in the tail, leaves a gap after `through`, the last accounted for:
 * the records between were missed, as teta-wot drops a subscriber's messages in a burst.
 */
export const leavesGap = (through: number | undefined, seq: number): boolean =>
  through !== undefined && seq > through + 1

/** The records kept: in the order of their numbers, each once, at most `most`. */
export class LogBook {
  readonly most: number
  readonly #entries: Entry[] = []
  #trimmed = false

  constructor(most: number = KEPT) {
    this.most = most
  }

  /** The records, the oldest first. */
  get entries(): readonly Entry[] {
    return this.#entries
  }

  /** How many are kept. */
  get size(): number {
    return this.#entries.length
  }

  /** The oldest record's number, if any is kept. */
  get first(): number | undefined {
    return this.#entries[0]?.seq
  }

  /** The newest record's number, if any is kept. */
  get last(): number | undefined {
    return this.#entries.at(-1)?.seq
  }

  /** Whether it holds as many as it may. */
  get full(): boolean {
    return this.#entries.length >= this.most
  }

  /** Whether it let the oldest go since it was cleared. */
  get trimmed(): boolean {
    return this.#trimmed
  }

  /** Adds `more`, each in its place, once; the oldest past `most` let go. How many were new. */
  add(more: Iterable<Entry>): number {
    const entries = this.#entries
    let added = 0
    for (const entry of more) {
      const last = entries.at(-1)
      if (last === undefined || entry.seq > last.seq) entries.push(entry)
      else {
        const at = place(entries, entry.seq)
        if (entries[at]?.seq === entry.seq) continue
        entries.splice(at, 0, entry)
      }
      added += 1
    }
    const over = entries.length - this.most
    if (over > 0) {
      entries.splice(0, over)
      this.#trimmed = true
    }
    return added
  }

  /** Lets every record go. */
  clear(): void {
    this.#entries.length = 0
    this.#trimmed = false
  }
}

/** Where a record numbered `seq` goes in `entries`, by its number: the first not before it. */
function place(entries: readonly Entry[], seq: number): number {
  let [low, high] = [0, entries.length]
  while (low < high) {
    const middle = (low + high) >>> 1
    if ((entries[middle]?.seq ?? seq) < seq) low = middle + 1
    else high = middle
  }
  return low
}

const decimal = (value: number) =>
  new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }).format(value)

/** A size in bytes, for people: in bytes, KB, MB or GB, of 1,024 each. */
export function sizeOf(bytes: number): string {
  if (bytes < 1024) return bytes === 1 ? '1 byte' : `${decimal(bytes)} bytes`
  const units = ['KB', 'MB', 'GB', 'TB']
  let value = bytes / 1024
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${decimal(value)} ${units[unit]}`
}

/** A record's time on the reader's clock, or as given if it isn't one. */
export function recordTime(moment: string, options: { timeZone?: string } = {}): string {
  const date = new Date(moment)
  if (Number.isNaN(date.getTime())) return moment
  return new Intl.DateTimeFormat(undefined, {
    timeStyle: 'medium',
    timeZone: options.timeZone,
  }).format(date)
}
