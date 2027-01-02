/**
 * A sequence's run, as the Sequence tab reads it (P4.08), after microscope's
 * `web/src/sequence/sequence.ts`: pure, so it is tested without a page.
 *
 * P4.06's `sequence` workflow (ADR-0050) takes a frame at its start, then one at each interval
 * within its duration, autofocused first if asked. Its run's log says, a line each
 * (`tetera-api-core`'s `workflow.rs`): the job it is queued as, and its start; its progress each
 * time it changes, as `38%, waiting, 8 of 21: Waiting for point 8, at 4 min 00 s`, its items the
 * frames taken of those it still means to take, its points less those it skipped; each
 * autofocus's own, with no phase, as `55%: Sweeping finely about 0.5 µm`; and the dataset it made,
 * once its first frame is taken. Its dataset's metadata says its settings, its points, when its
 * last is due and when it began; its job, once it is done, what it took.
 */
import type { InvocationRecord, OutputOf } from '../../api'
import type { Status } from '../status'

/** The sequence workflow's Thing. */
export const SEQUENCE = 'sequence'

/** The Gallery's Thing, where its dataset is. */
export const GALLERY = 'gallery'

/** Its run's job, as `run` ends with it. */
export type SequenceJob = OutputOf<'sequence', 'run'>

/** What a run does at a moment, as its progress says. */
export type Phase = 'waiting' | 'focusing' | 'capturing'

/** How far a run has got, as its latest line of progress says. */
export interface Progress {
  /** How far, from 0 to 1: the frames taken of those it means to take. */
  readonly fraction: number
  readonly phase: Phase
  /** The frames taken. */
  readonly taken: number
  /** The frames it means to take: its points, less those it skipped. */
  readonly expected: number
  /** What it does, in its words: `Waiting for point 8, at 4 min 00 s`. */
  readonly message: string
}

/** A run, as its log has said it so far. */
export interface Told {
  /** Its job's ID, once it is queued. */
  readonly job?: string | undefined
  /** Whether its job has started: it may wait its turn for the instrument first. */
  readonly started: boolean
  /** When its job started, by the service's clock, in UTC, as the line that said so has it. */
  readonly startedAt?: string | undefined
  /** Its dataset's ID, once it has made it. */
  readonly dataset?: string | undefined
  /** Its latest progress, if it has said any. */
  readonly progress?: Progress | undefined
  /** Its points, as its first progress says them: none is skipped before its first frame. */
  readonly points?: number | undefined
  /** What the autofocus before a point says, while it focuses: `Sweeping finely about 0.5 µm`. */
  readonly focusing?: string | undefined
}

/** A line of a run's log. */
export type LogLine = InvocationRecord['log'][number]

const UUID = '[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}'
const QUEUED = new RegExp(`^\`[^\`]+\` is queued as job (${UUID})(?::|$)`)
const STARTED = new RegExp(`^job (${UUID}) started$`)
const MADE = new RegExp(`^it made dataset (${UUID})$`)
const PROGRESS = /^(\d{1,3})%, (waiting|focusing|capturing), (\d+) of (\d+): (.*)$/s
/** An autofocus's progress: a percentage, no phase, then what it does. */
const DETAIL = /^\d{1,3}%: (.+)$/s

/** `message`, a line of progress, read: undefined if it isn't the sequence's own. */
export function progressOf(message: string): Progress | undefined {
  const found = PROGRESS.exec(message)
  if (found === null) return undefined
  const [, , phase, taken, expected, said] = found
  const counts = { taken: Number(taken), expected: Number(expected) }
  return {
    fraction: counts.expected > 0 ? Math.min(counts.taken / counts.expected, 1) : 0,
    phase: phase as Phase,
    ...counts,
    message: said ?? '',
  }
}

/**
 * What `log`, a run's so far, tells: its job, its dataset and its points from its first lines,
 * its progress and its autofocus from its last. A long run's log is long, so each is read from
 * the end it is nearer.
 *
 * teta-wot keeps an invocation's last 1,000 lines (`LOG_CAPACITY`), so a long run's first lines
 * go from its record: what they told is `before`'s, the same run's log as it was read last.
 */
export function readLog(
  log: readonly (Pick<LogLine, 'message'> & Partial<Pick<LogLine, 'created'>>)[],
  before?: Told,
): Told {
  let job: string | undefined
  let started = false
  let startedAt: string | undefined
  let dataset: string | undefined
  let points: number | undefined
  for (const { message, created } of log) {
    job ??= QUEUED.exec(message)?.[1]
    const begun = STARTED.exec(message)?.[1]
    if (begun !== undefined && !started) {
      job ??= begun
      started = true
      startedAt = created
    }
    dataset ??= MADE.exec(message)?.[1]
    points ??= progressOf(message)?.expected
    if (started && dataset !== undefined && points !== undefined) break
  }
  let progress: Progress | undefined
  let detail: string | undefined
  for (let i = log.length - 1; i >= 0 && progress === undefined; i -= 1) {
    const message = log[i]?.message ?? ''
    progress = progressOf(message)
    // An autofocus's lines after the sequence's latest: what it does while it focuses.
    if (progress === undefined) detail ??= DETAIL.exec(message)?.[1]
  }
  const focusing = progress?.phase === 'focusing' ? detail : undefined
  // Its progress says it has started, even where the line that said so isn't read.
  return {
    job: before?.job ?? job,
    started: before?.started === true || started || progress !== undefined,
    startedAt: before?.startedAt ?? startedAt,
    dataset: before?.dataset ?? dataset,
    progress,
    // Its first progress's, which a later one isn't once a point is skipped.
    points: before?.points ?? points,
    focusing,
  }
}

/**
 * How many points a sequence of `duration_s`, a frame every `interval_s`, takes: one at its start,
 * then one each interval within its duration, counted to the nanosecond, as the workflow counts
 * them. None for an interval that is none.
 */
export function pointsOf(interval_s: number, duration_s: number): number | undefined {
  const interval = Math.round(interval_s * 1e9)
  const duration = Math.round(duration_s * 1e9)
  if (!(interval > 0) || !(duration >= 0)) return undefined
  // Both are whole numbers of nanoseconds under 2^53, so their quotient floors true.
  return Math.floor(duration / interval) + 1
}

/** `seconds` as a clock says a time run or left, `h:mm:ss`, to the nearest second; never below 0. */
export function clock(seconds: number): string {
  const whole = Number.isFinite(seconds) ? Math.max(0, Math.round(seconds)) : 0
  const h = Math.floor(whole / 3_600)
  const m = Math.floor(whole / 60) % 60
  const s = whole % 60
  return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
}

/** `seconds` in words, as the workflow says them: `30 s`, `4 min 05 s`, `2 h 03 min`. */
export function spoken(seconds: number): string {
  const whole = Math.floor(seconds)
  if (whole < 60) {
    const tenths = Math.round(seconds * 10) / 10
    return Number.isInteger(tenths) ? `${tenths} s` : `${tenths.toFixed(1)} s`
  }
  if (whole < 3_600) return `${Math.floor(whole / 60)} min ${String(whole % 60).padStart(2, '0')} s`
  const minutes = String(Math.floor(whole / 60) % 60).padStart(2, '0')
  return `${Math.floor(whole / 3_600)} h ${minutes} min`
}

/** What the form says of a sequence's points, as it is set: `7 frames, one every 10 s for 1 min 00 s`. */
export function planOf(interval_s: unknown, duration_s: unknown): string | undefined {
  if (typeof interval_s !== 'number' || typeof duration_s !== 'number') return undefined
  const points = pointsOf(interval_s, duration_s)
  if (points === undefined) return undefined
  if (points === 1) return '1 frame, at its start'
  const every = spoken(interval_s)
  return `${points.toLocaleString('en-GB')} frames, one every ${every} for ${spoken(duration_s)}`
}

/** A sequence's dataset's metadata, as the workflow writes it (ADR-0050), as far as the tab reads it. */
export interface SequenceMetadata {
  /** Its points. */
  readonly points: number
  /** The time from one point to the next, ms. */
  readonly interval_ms: number
  /** When its last point is due, from its start, ms. */
  readonly last_ms: number
  /** When it began, in UTC. */
  readonly started: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

const finite = (value: unknown): value is number =>
  typeof value === 'number' && Number.isFinite(value)

/** `value`, a dataset's metadata, read as a sequence's: undefined if it isn't one. */
export function readMetadata(value: unknown): SequenceMetadata | undefined {
  if (!isRecord(value)) return undefined
  const { points, interval_ms, last_ms, started } = value
  if (!finite(points) || !finite(interval_ms) || !finite(last_ms)) return undefined
  if (typeof started !== 'string' || Number.isNaN(Date.parse(started))) return undefined
  return { points, interval_ms, last_ms, started }
}

/** What a sequence's job says it took, as `run`'s output has it (ADR-0050), as far as the tab reads it. */
export interface SequenceOutput {
  /** Its dataset's ID. */
  readonly dataset: string
  /** The frames it holds: one for each point taken. */
  readonly frames: number
  /** Its points. */
  readonly points: number
  /** The points skipped, whose intervals passed while the work before them ran. */
  readonly skipped: readonly number[]
  /** The points at which autofocus failed, each frame taken all the same. */
  readonly autofocus_failed: readonly number[]
  /** How long it ran, ms. */
  readonly ran_ms: number
}

const numbers = (value: unknown): value is number[] =>
  Array.isArray(value) && value.every((one) => finite(one))

/** What `job`, a run's, says it took: undefined if it says nothing a sequence's output says. */
export function outputOf(job: SequenceJob | undefined): SequenceOutput | undefined {
  const output: unknown = job?.result?.output
  if (!isRecord(output)) return undefined
  const { dataset, frames, points, skipped, autofocus_failed, ran_ms } = output
  if (typeof dataset !== 'string' || !finite(frames) || !finite(points) || !finite(ran_ms)) {
    return undefined
  }
  if (!numbers(skipped) || !numbers(autofocus_failed)) return undefined
  return { dataset, frames, points, skipped, autofocus_failed, ran_ms }
}

/** Where a run stands, for the tab's facts: each undefined that can't be said yet. */
export interface Standing {
  /** Its points. */
  readonly points?: number | undefined
  /** The frames taken. */
  readonly taken?: number | undefined
  /** The points skipped. */
  readonly skipped?: number | undefined
  /** How long it has run, s. */
  readonly ran?: number | undefined
  /** How long until its last point is due, s. */
  readonly left?: number | undefined
}

/**
 * Where a run stands: what its log has `told`, its dataset's `metadata` once it is read, and
 * `now` and when it `started`, in ms since the epoch.
 */
export function standingOf(
  told: Told,
  metadata: SequenceMetadata | undefined,
  now: number | undefined,
  started: number | undefined,
): Standing {
  const points = metadata?.points ?? told.points
  const expected = told.progress?.expected
  const skipped =
    points === undefined ? undefined : expected === undefined ? 0 : Math.max(0, points - expected)
  const ran =
    now === undefined || started === undefined ? undefined : Math.max(0, (now - started) / 1_000)
  const began = metadata === undefined ? undefined : Date.parse(metadata.started)
  const left =
    metadata === undefined || now === undefined || began === undefined
      ? undefined
      : Math.max(0, (metadata.last_ms - (now - began)) / 1_000)
  return {
    points,
    taken: told.progress?.taken ?? (told.job === undefined ? undefined : 0),
    skipped,
    ran,
    left,
  }
}

/** How a run ended, as the tab says it. */
export type Ending = 'done' | 'cancelled' | 'failed' | 'busy'

/** The kinds of error the service leads a failure's words with (ADR-0021). */
const KIND = /^(invalid_argument|not_found|busy|hardware|timeout|cancelled|internal): /

/** `message` without the kind of error the service leads it with, as a sentence: capital, stop. */
export function sentence(message: string): string {
  const said = message.replace(KIND, '').trim()
  if (said === '') return ''
  const capital = said.charAt(0).toUpperCase() + said.slice(1)
  return /[.!?…]$/.test(capital) ? capital : `${capital}.`
}

/**
 * What a sequence kept, in the workflow's words from its dataset's `reason`, as it says them of
 * a run cancelled or failed: `The sequence kept 9 frames of its 21 points, skipping none, and ran
 * 4 min 24 s.` Undefined if the reason doesn't say.
 */
export function keptOf(reason: string | null | undefined): string | undefined {
  if (typeof reason !== 'string') return undefined
  const found = /the sequence kept [^:]+/.exec(reason)?.[0]
  return found === undefined ? undefined : sentence(found)
}

/** How a sequence's end is said: what it came to, and what it did. */
export interface EndSaid {
  readonly ending: Ending
  readonly title: string
  readonly text: string
}

/** What is known of a run's end, for its words. */
export interface EndFacts {
  /** Its job, if it completed. */
  readonly job?: SequenceJob | undefined
  /** How it didn't complete, if it didn't: cancelled, busy or failed, and its words. */
  readonly failure?: { readonly kind: 'cancelled' | 'busy' | 'failed'; readonly message: string }
  /** Its dataset, as the Gallery last said it, if it made one. */
  readonly dataset?:
    { readonly state: string; readonly reason?: string | null; readonly frames: number } | undefined
}

/** What a run's end says, from what is known of it. */
export function endOf({ job, failure, dataset }: EndFacts): EndSaid {
  if (failure === undefined) {
    const summary = job?.result?.summary
    const text =
      summary === undefined || summary === '' ? 'It took every point.' : sentence(summary)
    return { ending: 'done', title: 'The sequence is done', text }
  }
  if (failure.kind === 'busy') {
    return { ending: 'busy', title: 'The microscope is busy', text: sentence(failure.message) }
  }
  const title = failure.kind === 'cancelled' ? 'The sequence was cancelled' : 'The sequence failed'
  const ending = failure.kind === 'cancelled' ? 'cancelled' : 'failed'
  if (dataset === undefined) {
    const text =
      failure.kind === 'cancelled'
        ? 'It was cancelled before its first frame.'
        : sentence(failure.message)
    return { ending, title, text }
  }
  if (dataset.state === 'writing') {
    return { ending, title, text: 'It is keeping the frames it took…' }
  }
  const kept = keptOf(dataset.reason) ?? `It kept ${counted(dataset.frames, 'frame')}.`
  if (failure.kind === 'cancelled') return { ending, title, text: kept }
  const why = sentence(failure.message.replace(/the sequence kept [^:]+: /, ''))
  return { ending, title, text: why === '' ? kept : `${why} ${kept}` }
}

/** `n` of `what`, in words: `1 frame`, `9 frames`. */
export function counted(n: number, what: string): string {
  return `${n.toLocaleString('en-GB')} ${what}${n === 1 ? '' : 's'}`
}

/** The names the server's log gives a workflow's own lines (`TracingLog`), at their end. */
const NAMED = new RegExp(` job=${UUID} workflow=[^\\s=]+$`)

/**
 * A line of a run's log as the tab shows it: the workflow's own, logged on its job's thread, less
 * the job and the workflow the server's log names it by, which are the run's and its autofocus's.
 */
export function lineOf(message: string): string {
  return message.replace(NAMED, '')
}

/** The most lines of a run's log the tab shows: a week's sequence says tens of thousands. */
export const LOG_SHOWN = 500

/** A run's log as the tab shows it: its last `most` lines, and how many before them it leaves out. */
export function linesOf(
  log: readonly LogLine[],
  most: number,
): { readonly lines: readonly LogLine[]; readonly before: number } {
  const before = Math.max(0, log.length - most)
  return { lines: log.slice(before), before }
}

/**
 * The job that holds the instrument, for people: the lock's holder where a job holds it, else a
 * job that runs; undefined while it is free. As the Control tab's autofocus asks it (P3.10): jobs
 * wait their turn for the instrument, so the tab says which holds it rather than queue behind it.
 * An action outside any job, such as a move, holds it for a moment: a sequence started then waits
 * its turn, rather than be refused for a lock that goes a moment later (P4.10), as the Slide Scan
 * tab's start has it (P4.07).
 */
export function holderOf(status: Status | undefined): string | undefined {
  if (status === undefined) return undefined
  const holder = status.lock.holder
  if (holder !== null && holder !== undefined && holder.claim.work.type === 'job') {
    return holder.claim.title
  }
  return status.jobs.find((job) => job.state === 'running')?.title
}
