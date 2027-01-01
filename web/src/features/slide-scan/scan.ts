/**
 * A scan's run, as the Slide Scan tab reads it (P4.07), after microscope's `web/src/scan/scan.ts`:
 * pure, so it is tested without a page.
 *
 * The tab chooses among the service's scan workflows, every workflow in `Category::Scan`, as the
 * `extensions` Thing's `workflows` lists them with their categories (P4.07's property). P4.02's
 * four, `snake_workflow`, `raster_workflow`, `positions_workflow` and `histo_scan_workflow`, are
 * among them, with P3.03's `z_stack` and `smart_stack` and any an extension registers.
 *
 * A run's log says, a line each (`tetera-api-core`'s `workflow.rs`): the job it is queued as, and
 * its start; its progress each time it changes; the datasets it makes, the scan's first, then, as it
 * stitches itself, the stitched image's; and the workflow's own lines, each ending with the job and
 * the workflow the server's log names them by. P4.02's scans say their progress in phases:
 * `50%, imaging, 3 of 6: Site 4 of 6, at (1234.5, -67.8) µm: 3 images taken`, the images taken of
 * those planned, or `imaging, 3 done: …` where none are, as the histo scan's spiral plans none;
 * then `returning`, `stitching`, and the stitch's own, `placing` and `drawing`. Within a site, a
 * smart stack's and an autofocus's say how far each has got, with no phase: `12%: Attempt 1: plane 3
 * at 4.0 µm`. Their job, once it is done, says what the scan took and how its stitching went
 * (`tetera_wf_scan::record::ScanOutput`).
 */
import type { InvocationRecord, OutputOf } from '../../api'
import type { Status } from '../status'

/** The `extensions` Thing, whose `workflows` says what each workflow is for. */
export const EXTENSIONS = 'extensions'

/** The Gallery's Thing, where a scan's dataset is. */
export const GALLERY = 'gallery'

/** The category of the workflows the tab chooses among. */
export const SCAN = 'scan'

/** The workflow chosen when none has been: OpenFlexure's default, for a tissue section. */
export const HISTO = 'histo_scan_workflow'

/** A scan's run's job, as `run` ends with it: every workflow's is a job. */
export type ScanJob = OutputOf<'snake_workflow', 'run'>

/** A workflow the tab offers: its ID, which names its Thing, its name and its blurb. */
export interface ScanWorkflow {
  readonly id: string
  readonly name: string
  readonly blurb: string
  /** The extension that registered it. */
  readonly by: string
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

const finite = (value: unknown): value is number =>
  typeof value === 'number' && Number.isFinite(value)

/**
 * The scan workflows in `workflows`, the `extensions` Thing's `workflows` as it reads, whose Thing
 * the service serves, as `served` says: by their names, as people read them.
 */
export function scansOf(workflows: unknown, served: (id: string) => boolean): ScanWorkflow[] {
  if (!Array.isArray(workflows)) return []
  const scans: ScanWorkflow[] = []
  for (const one of workflows as unknown[]) {
    if (!isRecord(one) || one.category !== SCAN) continue
    const { id, name, blurb, by } = one
    if (typeof id !== 'string' || typeof name !== 'string' || !served(id)) continue
    scans.push({
      id,
      name,
      blurb: typeof blurb === 'string' ? blurb : '',
      by: typeof by === 'string' ? by : '',
    })
  }
  return scans.sort((a, b) => a.name.localeCompare(b.name, 'en-GB') || a.id.localeCompare(b.id))
}

/** The workflow to show of `scans`: `wanted`, if it is one, else the histo scan, else the first. */
export function chosenOf(scans: readonly ScanWorkflow[], wanted: string | undefined) {
  const ids = scans.map((scan) => scan.id)
  if (wanted !== undefined && ids.includes(wanted)) return wanted
  return ids.includes(HISTO) ? HISTO : ids[0]
}

/** A line of a run's log. */
export type LogLine = InvocationRecord['log'][number]

/** What a P4.02 scan does at a site, as its progress says: on its way there, or imaging it. */
export type SitePhase = 'moving' | 'imaging'

/** What a scan does once its sites are done, as its progress says: the stitch's two are its own. */
export type EndPhase = 'returning' | 'stitching' | 'placing' | 'drawing'

/** How far a scan has got among its sites, as the latest of its own progress says. */
export interface SiteProgress {
  readonly phase: SitePhase
  /** The images taken. */
  readonly images: number
  /** The images planned, where the plan knows them: a spiral's doesn't. */
  readonly planned?: number | undefined
  /** The site it is at, from 1, as people count, and of how many, where the plan knows them. */
  readonly site?: number | undefined
  readonly sites?: number | undefined
  /** What it says: `Site 4 of 6, at (1234.5, -67.8) µm: 3 images taken`. */
  readonly message: string
}

/** What a run says of itself at a moment: its progress, as any workflow tells it. */
export interface Said {
  /** How far, from 0 to 1, where it says. */
  readonly fraction?: number | undefined
  /** Its phase, where it names one. */
  readonly phase?: string | undefined
  /** Its items done, and of how many, where it counts them. */
  readonly done?: number | undefined
  readonly total?: number | undefined
  readonly message: string
}

const UUID = '[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}'
const QUEUED = new RegExp(`^\`[^\`]+\` is queued as job (${UUID})(?::|$)`)
const STARTED = new RegExp(`^job (${UUID}) started$`)
const MADE = new RegExp(`^it made dataset (${UUID})$`)
/** A line of progress, as `tetera-api-core`'s `progress_line` says one. */
const PROGRESS =
  /^(?:(\d{1,3})%(?:, |: |$))?(?:([a-z][a-z_]*)(?:, |: |$))?(?:(\d+) (?:of (\d+)|done)(?:: |$))?(.*)$/s
const SITE = /^Site (\d+)(?: of (\d+))?, at /
const SITE_PHASES: readonly string[] = ['moving', 'imaging']
const END_PHASES: readonly string[] = ['returning', 'stitching', 'placing', 'drawing']
const PHASES: readonly string[] = [...SITE_PHASES, ...END_PHASES]

/**
 * `message`, read as a line of progress: undefined if it says no more than words, as the
 * workflow's own lines and the job's do, which no percentage, phase or count leads.
 */
export function saidOf(message: string): Said | undefined {
  if (NAMED.test(message) || MADE.test(message) || STARTED.test(message)) return undefined
  if (QUEUED.test(message)) return undefined
  const found = PROGRESS.exec(message)
  if (found === null) return undefined
  const [, percent, phase, done, total, words] = found
  if (percent === undefined && phase === undefined && done === undefined) return undefined
  // A phase alone leads its words, as `returning: Taking the stage back`, or is all there is.
  const alone = percent === undefined && done === undefined
  if (alone && !message.startsWith(`${phase}: `) && !PHASES.includes(message)) return undefined
  return {
    fraction: percent === undefined ? undefined : Math.min(Number(percent) / 100, 1),
    phase,
    done: done === undefined ? undefined : Number(done),
    total: total === undefined ? undefined : Number(total),
    message: words ?? '',
  }
}

/** `said`, a line of progress, as a P4.02 scan's own among its sites: undefined if it isn't. */
export function siteProgressOf(said: Said | undefined): SiteProgress | undefined {
  if (said?.phase === undefined || !SITE_PHASES.includes(said.phase) || said.done === undefined) {
    return undefined
  }
  const site = SITE.exec(said.message)
  return {
    phase: said.phase as SitePhase,
    images: said.done,
    planned: said.total,
    site: site === null ? undefined : Number(site[1]),
    sites: site?.[2] === undefined ? undefined : Number(site[2]),
    message: said.message,
  }
}

/** A run, as its log has said it so far. */
export interface Told {
  /** Its job's ID, once it is queued. */
  readonly job?: string | undefined
  /** Whether its job has started: it may wait its turn for the instrument first. */
  readonly started: boolean
  /** When its job started, by the service's clock, in UTC, as the line that said so has it. */
  readonly startedAt?: string | undefined
  /** Its dataset's ID, the first it made: the scan's, or the stack's. */
  readonly dataset?: string | undefined
  /** How far it has got among its sites, as a P4.02 scan's latest of its own says. */
  readonly sites?: SiteProgress | undefined
  /** Its latest progress of any kind, and what it does now, in words. */
  readonly latest?: Said | undefined
  /** What it does once its sites are done, where it has come to that. */
  readonly ending?: EndPhase | undefined
  /** What it does now, in its words: its latest progress, with what a stack says within it. */
  readonly doing?: string | undefined
  /** What a P4.02 scan took, as it says once it was cancelled or failed. */
  readonly took?: Taken | undefined
  /** Whether a P4.02 scan says, since its last site, that the stage is back where it began. */
  readonly returned: boolean
}

/** What a P4.02 scan took, as its engine counts it: `4 images at 4 sites in 30.8 s`. */
export interface Taken {
  readonly images: number
  readonly sites: number
  /** How long it took, in its words: `30.8 s`, `1 min 12 s`. */
  readonly time: string
}

const TOOK = /\btook (\d[\d,]*) images? at (\d[\d,]*) sites? in (.+?)(?=, kept|[;:]|$)/
/** A P4.02 scan's line that says it was cancelled or failed, and what it took. */
const ABANDONED = /^The scan [^:]*: .*; it took /
/** A P4.02 scan's line that says the stage is back where it began. */
const RETURNED = /^The stage is back where the scan began\b/

/**
 * What `text` says a P4.02 scan took, in its engine's words: its line that says it was cancelled,
 * `…; it took 1 image at 1 site in 9.4 s`, or its failure's, `the scan took 3 images at 3 sites
 * in 12.3 s, kept incomplete as dataset …`. Undefined if it doesn't say.
 */
export function takenOf(text: string): Taken | undefined {
  const found = TOOK.exec(text)
  if (found === null) return undefined
  const [, images = '0', sites = '0', time = ''] = found
  const n = (words: string) => Number(words.replace(/,/g, ''))
  return { images: n(images), sites: n(sites), time: time.trim() }
}

/**
 * What `log`, a run's so far, tells: its job, its start and its dataset from its first lines, its
 * progress from its last. A long run's log is long, so each is read from the end it is nearer.
 *
 * teta-wot keeps an invocation's last 1,000 lines (`LOG_CAPACITY`), and a scan's smart stacks say
 * several lines a site, so a long scan's first lines go from its record: what they told is
 * `before`'s, the same run's log as it was read last.
 */
export function readLog(
  log: readonly (Pick<LogLine, 'message'> & Partial<Pick<LogLine, 'created'>>)[],
  before?: Told,
): Told {
  let job: string | undefined
  let started = false
  let startedAt: string | undefined
  let dataset: string | undefined
  for (const { message, created } of log) {
    job ??= QUEUED.exec(message)?.[1]
    const begun = STARTED.exec(message)?.[1]
    if (begun !== undefined && !started) {
      job ??= begun
      started = true
      startedAt = created
    }
    dataset ??= MADE.exec(message)?.[1]
    if (started && dataset !== undefined) break
  }
  // From the end: the latest progress, the words said within it since, what a scan abandoned
  // says it took, and the last of a scan's own among its sites, where the reading stops.
  let latest: Said | undefined
  let within: Said | undefined
  let sites: SiteProgress | undefined
  let ending: EndPhase | undefined
  let took: Taken | undefined
  let returned = false
  for (let i = log.length - 1; i >= 0; i -= 1) {
    const message = log[i]?.message ?? ''
    if (NAMED.test(message)) {
      const own = lineOf(message)
      if (took === undefined && ABANDONED.test(own)) {
        took = takenOf(own.slice(own.lastIndexOf('; it took ')))
      }
      returned ||= RETURNED.test(own)
      continue
    }
    const said = saidOf(message)
    if (said === undefined) continue
    if (said.phase === undefined) {
      // A stack's or an autofocus's, within the phase before it, or a workflow's that has none.
      if (latest === undefined) within ??= said
      continue
    }
    latest ??= said
    if (END_PHASES.includes(said.phase)) {
      ending ??= said.phase as EndPhase
      continue
    }
    sites = siteProgressOf(said)
    break
  }
  latest ??= within
  return {
    job: before?.job ?? job,
    // Its progress says it has started, even where the line that said so isn't read.
    started: before?.started === true || started || latest !== undefined,
    startedAt: before?.startedAt ?? startedAt,
    dataset: before?.dataset ?? dataset,
    sites: sites ?? before?.sites,
    latest,
    ending,
    doing: doingOf(latest, within),
    took: took ?? before?.took,
    returned,
  }
}

/** What a run does now, in words: its phase's words, and what is said within its phase. */
function doingOf(latest: Said | undefined, within: Said | undefined): string | undefined {
  if (latest === undefined) return undefined
  if (within === undefined || within === latest || within.message === '') return latest.message
  return latest.message === '' ? within.message : `${latest.message}: ${within.message}`
}

/** The images a run has taken, and of how many where that is known. */
export interface Images {
  readonly taken?: number | undefined
  readonly planned?: number | undefined
}

/**
 * The images a run has taken, of how many where that is known: its job's count once a P4.02 scan
 * has ended; else the more of its progress's count and its dataset's frames, as the Gallery last
 * said them, since a scan says its progress as it comes to a site and not as it leaves it; a
 * stack's planes as its progress counts them; else its dataset's frames alone.
 */
export function imagesOf(
  told: Told,
  dataset: { readonly frames: number; readonly planned?: number | null | undefined } | undefined,
  output: ScanOutput | undefined,
): Images {
  const frames = dataset?.frames
  // A scan's own count, among its sites; else, as a stack's, the latest progress's.
  const counted = told.sites ?? { images: told.latest?.done, planned: told.latest?.total }
  const planned = counted.planned ?? dataset?.planned ?? undefined
  if (output !== undefined) return { taken: output.images, planned }
  const said = counted.images
  if (said === undefined) return { taken: frames, planned }
  return { taken: Math.max(said, frames ?? 0), planned }
}

/** `seconds` as a clock says a time run, `h:mm:ss`, to the nearest second; never below 0. */
export function clock(seconds: number): string {
  const whole = Number.isFinite(seconds) ? Math.max(0, Math.round(seconds)) : 0
  const h = Math.floor(whole / 3_600)
  const m = Math.floor(whole / 60) % 60
  const s = whole % 60
  return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
}

/** `n` of `what`, in words: `1 image`, `9 images`. */
export function counted(n: number, what: string): string {
  return `${n.toLocaleString('en-GB')} ${what}${n === 1 ? '' : 's'}`
}

/** How a P4.02 scan's stitching went, as its job's output says. */
export type Stitching =
  | { readonly outcome: 'not_asked' | 'nothing_taken' }
  | { readonly outcome: 'stitched'; readonly dataset?: string | null; readonly summary: string }
  | { readonly outcome: 'skipped' | 'failed'; readonly why: string }

/** What a P4.02 scan's job says it took, as `run`'s output has it (ADR-0051), as far as the tab reads it. */
export interface ScanOutput {
  /** Its dataset: none if it took no image. */
  readonly dataset: string | null
  readonly images: number
  readonly sites: number
  /** The sites of glass it passed by. */
  readonly glass: number
  /** The sites where a focus wasn't found, autofocus failed, or the site's work failed. */
  readonly failures: number
  /** How long it took, s, from its start until the stage was back. */
  readonly seconds: number
  /** Why its plan ended, as `all_visited`, where it says. */
  readonly ended: string | null
  readonly stitching: Stitching
}

/** `value`, a scan's output's `stitching`, read: undefined if it isn't one. */
function stitchingOf(value: unknown): Stitching | undefined {
  if (!isRecord(value)) return undefined
  const { outcome } = value
  if (outcome === 'not_asked' || outcome === 'nothing_taken') return { outcome }
  if (outcome === 'stitched' && typeof value.summary === 'string') {
    const dataset = typeof value.dataset === 'string' ? value.dataset : null
    return { outcome, dataset, summary: value.summary }
  }
  if ((outcome === 'skipped' || outcome === 'failed') && typeof value.why === 'string') {
    return { outcome, why: value.why }
  }
  return undefined
}

/** What `job`, a run's, says it took: undefined if it says nothing a P4.02 scan's output says. */
export function outputOf(job: ScanJob | undefined): ScanOutput | undefined {
  const output: unknown = job?.result?.output
  if (!isRecord(output)) return undefined
  const { dataset, images, sites, glass, failures, seconds, ended } = output
  if (dataset !== null && typeof dataset !== 'string') return undefined
  if (![images, sites, glass, failures, seconds].every(finite)) return undefined
  const stitching = stitchingOf(output.stitching)
  if (stitching === undefined) return undefined
  return {
    dataset,
    images: images as number,
    sites: sites as number,
    glass: glass as number,
    failures: failures as number,
    seconds: seconds as number,
    ended: typeof ended === 'string' ? ended : null,
    stitching,
  }
}

/** The dataset a run's `job` made first, as its result lists them: the scan's, or the stack's. */
export function madeOf(job: ScanJob | undefined): string | undefined {
  const made: unknown = job?.result?.datasets
  return Array.isArray(made) && typeof made[0] === 'string' ? made[0] : undefined
}

/** The stitched image's dataset, where a scan's stitching made one. */
export function stitchedOf(output: ScanOutput | undefined): string | undefined {
  const stitching = output?.stitching
  return stitching?.outcome === 'stitched' ? (stitching.dataset ?? undefined) : undefined
}

/** How a run ended, as the tab says it: refused is a run that failed before it did anything. */
export type Ending = 'done' | 'cancelled' | 'refused' | 'failed' | 'busy'

/** The kinds of error the service leads a failure's words with (ADR-0021). */
const KIND = /^(invalid_argument|not_found|busy|hardware|timeout|cancelled|internal): /

/** `message` without the kind of error the service leads it with, as a sentence: capital, stop. */
export function sentence(message: string): string {
  const said = message.replace(KIND, '').trim()
  if (said === '') return ''
  const capital = said.charAt(0).toUpperCase() + said.slice(1)
  return /[.!?…]$/.test(capital) ? capital : `${capital}.`
}

/** How a run's end is said: what it came to, and what it did. */
export interface EndSaid {
  readonly ending: Ending
  readonly title: string
  readonly text: string
}

/** How a run didn't complete, if it didn't, and its words. */
export interface Failure {
  /** Refused is the workflow's own refusal (`invalid_argument`), before it did anything. */
  readonly kind: 'cancelled' | 'busy' | 'refused' | 'failed'
  readonly message: string
}

/** What is known of a run's end, for its words. */
export interface EndFacts {
  /** Its job, if it completed. */
  readonly job?: ScanJob | undefined
  /** How it didn't complete, if it didn't. */
  readonly failure?: Failure | undefined
  /** The images its dataset holds, as the Gallery last said it, if it made one. */
  readonly frames?: number | undefined
  /** What it took, as its log said once it was cancelled or failed. */
  readonly took?: Taken | undefined
  /** Whether its log says the stage is back where the scan began. */
  readonly returned?: boolean | undefined
}

/** What an abandoned scan kept, in words: `It kept 1 image, from 1 site, in 9.4 s.` */
function keptSaid(took: Taken | undefined, frames: number | undefined): string {
  if (took !== undefined) {
    return `It kept ${counted(took.images, 'image')}, from ${counted(took.sites, 'site')}, in ${took.time}.`
  }
  return frames === undefined
    ? 'It kept the images it took.'
    : `It kept ${counted(frames, 'image')}.`
}

/** What a run's end says, from what is known of it. */
export function endOf({ job, failure, frames, took, returned }: EndFacts): EndSaid {
  if (failure === undefined) {
    const summary = job?.result?.summary
    const text = summary === undefined || summary === '' ? 'It is done.' : sentence(summary)
    return { ending: 'done', title: 'The scan is done', text }
  }
  switch (failure.kind) {
    case 'busy':
      return { ending: 'busy', title: 'The microscope is busy', text: sentence(failure.message) }
    case 'refused':
      return { ending: 'refused', title: 'The scan didn’t start', text: sentence(failure.message) }
    case 'cancelled':
    case 'failed':
      break
  }
  const cancelled = failure.kind === 'cancelled'
  const title = cancelled ? 'The scan was cancelled' : 'The scan failed'
  const taken = took ?? takenOf(failure.message)
  const none = (taken?.images ?? frames ?? 0) === 0
  const back = returned === true ? ' The stage went back to where the scan began.' : ''
  // In the engine's words, what failed follows what the scan took: `the scan took …: why`.
  const why = cancelled ? '' : sentence(failure.message.replace(/^.*?the scan took [^:]*: /, ''))
  if (none) {
    const text = cancelled ? 'It was cancelled before its first image.' : why
    return { ending: failure.kind, title, text: `${text}${back}`.trim() }
  }
  const kept = keptSaid(taken, frames)
  return { ending: failure.kind, title, text: `${why} ${kept}${back}`.trim() }
}

/** What a scan's stitching came to, in words, for its end: undefined where there is nothing to say. */
export function stitchingSaid(output: ScanOutput | undefined): string | undefined {
  const stitching = output?.stitching
  switch (stitching?.outcome) {
    case undefined:
    case 'nothing_taken':
      return undefined
    case 'not_asked':
      return 'It wasn’t stitched, as its settings asked: its card in the Gallery stitches it.'
    case 'stitched':
      return sentence(stitching.summary)
    case 'skipped':
      return `It wasn’t stitched: ${sentence(stitching.why)}`
    case 'failed':
      return `Its stitching failed: ${sentence(stitching.why)} Its card in the Gallery stitches it again.`
  }
}

/** The names the server's log gives a workflow's own lines (`TracingLog`), at their end. */
const NAMED = new RegExp(` job=${UUID} workflow=[^\\s=]+$`)

/**
 * A line of a run's log as the tab shows it: the workflow's own, logged on its job's thread, less
 * the job and the workflow the server's log names it by, which are the run's, its stacks' and its
 * stitch's.
 */
export function lineOf(message: string): string {
  return message.replace(NAMED, '')
}

/** The most lines of a run's log the tab shows: a long scan says tens of thousands. */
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
 * job that runs; undefined while it is free. Jobs wait their turn for the instrument, so the tab
 * says which holds it rather than queue a scan behind it, as the Control tab's autofocus does
 * (P3.10). An action outside any job, such as a move, holds it for a moment: a scan started then
 * waits its turn, rather than be refused for a lock that goes a moment later.
 */
export function holderOf(status: Status | undefined): string | undefined {
  if (status === undefined) return undefined
  const holder = status.lock.holder
  if (holder !== null && holder !== undefined && holder.claim.work.type === 'job') {
    return holder.claim.title
  }
  return status.jobs.find((job) => job.state === 'running')?.title
}

/** A tile of a live mosaic's outline, in the drawing's pixels (P4.05). */
export interface Tile {
  /** The frame it is, from 0 in the order they were taken. */
  readonly frame: number
  /** The site it was taken at, from 0 in the order the scan visited them, where it says. */
  readonly site?: number | undefined
  readonly x: number
  readonly y: number
  readonly width: number
  readonly height: number
}

/** A live mosaic's outline, as `/api/v1/mosaics/{dataset}/tiles` gives it (P4.05), as far as the tab reads it. */
export interface Outline {
  /** The frames it has taken in, drawn or passed by. */
  readonly frames: number
  /** The drawing's size, px. */
  readonly width: number
  readonly height: number
  readonly tiles: readonly Tile[]
  /** Whether its scan has finished. */
  readonly finished: boolean
}

/** `value`, a live mosaic's outline as the service gives it, read: undefined if it isn't one. */
export function readOutline(value: unknown): Outline | undefined {
  if (!isRecord(value)) return undefined
  const { frames, width, height, tiles, finished } = value
  if (![frames, width, height].every(finite) || !Array.isArray(tiles)) return undefined
  const read: Tile[] = []
  for (const tile of tiles as unknown[]) {
    if (!isRecord(tile)) return undefined
    const { frame, x, y, width: w, height: h } = tile
    if (![frame, x, y, w, h].every(finite)) return undefined
    const site = isRecord(tile.site) && finite(tile.site.index) ? tile.site.index : undefined
    read.push({
      frame: frame as number,
      site,
      x: x as number,
      y: y as number,
      width: w as number,
      height: h as number,
    })
  }
  return {
    frames: frames as number,
    width: width as number,
    height: height as number,
    tiles: read,
    finished: finished === true,
  }
}
