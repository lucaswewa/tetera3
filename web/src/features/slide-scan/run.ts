/**
 * The Slide Scan tab's run (P4.07), after microscope's `useScan` in `web/src/scan/scan.ts`: the
 * service's scan workflows offered and one chosen; a run of it started, followed, cancelled and
 * ended; and one started elsewhere picked up.
 *
 * - **Offered:** every workflow in the `scan` category, as the `extensions` Thing's `workflows`
 *   says (P4.07), whose Thing the service serves: P4.02's four, P3.03's stacks and any an
 *   extension registers. The one chosen is kept in the browser; the histo scan until one is.
 * - **Started** as it is set, its settings kept (ADR-0014): the form's writes done first, then,
 *   as the Control tab's autofocus does, the instrument's status asked whether another job holds
 *   it, which is said rather than queued behind. A refusal, which the workflow says before
 *   anything moves, is said beside the form.
 * - **Followed** by its invocation (ADR-0022), whose log tells its job, its progress and its
 *   dataset, kept as it is read, as the log's first lines go from a long run's record; the dataset,
 *   once it is made, read from the Gallery (P1.19) as the Gallery tells its changes.
 * - **Timed** from the service's own times, in UTC: its job's start as its log says it, then, once
 *   it has ended, its job's start and end; by the browser's clock while it runs, which on the
 *   instrument's own laptop is the service's.
 * - **Picked up:** a run of any scan workflow, as another tab or a script started it, once the
 *   status lists its job while the tab shows its form.
 * - **Ended:** how it came out, until the tab is set up for another.
 *
 * Gone from the page, the tab stops following its run, which goes on on the service: shown again,
 * the tab picks it up.
 */
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ApiError,
  consume,
  messageOf,
  useConnectionStore,
  useThing,
  useThingsStore,
  type ConsumedThing,
  type Invocation,
  type InvocationRecord,
} from '../../api'
import { settled } from '../../server-ui'
import { Rereader, type Changed, type Details } from '../gallery'
import { readStatus, useInstrumentStatus } from '../status'
import { useSlideScanPreferences } from './preferences'
import {
  EXTENSIONS,
  GALLERY,
  chosenOf,
  endOf,
  holderOf,
  imagesOf,
  madeOf,
  outputOf,
  readLog,
  scansOf,
  stitchedOf,
  type EndFacts,
  type EndSaid,
  type Failure,
  type ScanJob,
  type Told,
} from './scan'

/** How often the time shown is said again while a run goes, ms. */
export const TICK = 1_000

/** What the pane shows: the form, a run starting, a run going, or how one ended. */
export type Shown = 'form' | 'starting' | 'running' | 'ended'

/** Something said beside the form: why a run didn't start, or how one ended before it began. */
export interface Said {
  readonly tone: 'info' | 'success' | 'warning' | 'danger'
  readonly title: string
  readonly text: string
}

/** How `error`, a run's end that isn't its completion, is known. */
export function failureOf(error: unknown): Failure {
  const message = messageOf(error)
  if (error instanceof ApiError) {
    if (error.kind === 'cancelled') return { kind: 'cancelled', message }
    if (error.kind === 'busy') return { kind: 'busy', message }
    if (error.reason === 'invalid_argument') return { kind: 'refused', message }
  }
  return { kind: 'failed', message }
}

/** The tone an end is said in. */
export function toneOf(said: EndSaid): Said['tone'] {
  switch (said.ending) {
    case 'done':
      return 'success'
    case 'cancelled':
      return 'info'
    case 'busy':
    case 'refused':
      return 'warning'
    case 'failed':
      return 'danger'
  }
}

/** Milliseconds since the epoch at `at`, a time in RFC 3339: undefined if it isn't one. */
function msOf(at: string | null | undefined): number | undefined {
  const parsed = at === null || at === undefined ? Number.NaN : Date.parse(at)
  return Number.isNaN(parsed) ? undefined : parsed
}

/** The Slide Scan tab's run, while the calling component lasts. */
export function useScanRun() {
  const connection = useConnectionStore()
  const things = useThingsStore()
  const extensions = useThing(EXTENSIONS)
  const gallery = useThing(GALLERY)
  const statusThing = useThing('status')
  const instrument = useInstrumentStatus()
  const preferences = useSlideScanPreferences()

  // The workflows, as the `extensions` Thing lists them: read again as the service is described
  // again, as it is once it has restarted with other extensions.
  const listed = shallowRef<unknown>()
  /** Why the workflows couldn't be listed, the last time they were asked for. */
  const unlisted = ref<string>()
  async function list(): Promise<void> {
    const thing = extensions.value
    if (thing === undefined) return
    try {
      listed.value = await thing.read('workflows')
      unlisted.value = undefined
    } catch (error) {
      unlisted.value = messageOf(error)
    }
  }
  watch(
    extensions,
    (thing) => {
      if (thing !== undefined) void list()
    },
    { immediate: true },
  )

  /** The scan workflows offered, by name. */
  const scans = computed(() =>
    scansOf(listed.value, (id) => connection.descriptions?.[id] !== undefined),
  )
  /** The ID of the one shown in the form. */
  const chosen = computed(() => chosenOf(scans.value, preferences.workflow))
  /** The one shown in the form. */
  const workflow = computed(() => scans.value.find((scan) => scan.id === chosen.value))

  /** Chooses the scan workflow `id`, if it is one offered: kept for the next visit. */
  function choose(id: string): void {
    if (scans.value.some((scan) => scan.id === id)) preferences.workflow = id
  }

  /** Workflow `id`'s Thing, while the service describes it. */
  function thingFor(id: string): ConsumedThing | undefined {
    const td = connection.descriptions?.[id]
    return td === undefined ? undefined : consume(connection.client, id, td)
  }

  /** The run shown, as its invocation last said it: from its start until the tab is set up again. */
  const record = shallowRef<InvocationRecord>()
  /** The ID of the workflow it is a run of. */
  const runOf = ref<string>()
  /** Its invocation, while it is followed. */
  const following = shallowRef<Invocation<ScanJob>>()
  /** Start pressed, until its run has begun, or was refused. */
  const starting = ref(false)
  /** Cancel pressed, until the run has ended. */
  const cancelling = ref(false)
  /** How it ended, once it has. */
  const ended = shallowRef<EndFacts>()
  /** Its dataset, as the Gallery last said it. */
  const details = shallowRef<Details>()
  /** What is said beside the form: why the last run didn't start, or didn't get far. */
  const said = shallowRef<Said>()
  /** Why the Gallery couldn't say the run's dataset, the last time it was asked. */
  const unread = ref<string>()
  /** Why Cancel didn't, if it didn't. */
  const uncancelled = ref<string>()

  /**
   * What its log told, read as each record comes, with what the same run's record before told:
   * teta-wot keeps an invocation's last 1,000 lines, so a long run's first, which say its job, its
   * start and its dataset, go from it. In step with the record, before anything reads it.
   */
  const told = shallowRef<Told>(readLog([]))
  watch(
    record,
    (next, before) => {
      const same = next !== undefined && next.id === before?.id
      told.value = readLog(next?.log ?? [], same ? told.value : undefined)
    },
    { flush: 'sync' },
  )
  const job = computed(() => ended.value?.job)
  const output = computed(() => outputOf(job.value))
  const dataset = computed(() => told.value.dataset ?? output.value?.dataset ?? madeOf(job.value))
  /** The stitched image's dataset, where the scan stitched itself as it ended. */
  const stitched = computed(() => stitchedOf(output.value))
  /** The dataset's card and state, as the Gallery last said them, if they are the dataset's. */
  const mine = computed(() => {
    const found = details.value
    return found !== undefined && found.dataset.id === dataset.value ? found : undefined
  })
  const shown = computed<Shown>(() => {
    if (starting.value) return 'starting'
    if (ended.value !== undefined) return 'ended'
    return record.value === undefined ? 'form' : 'running'
  })
  /** The name of the workflow the run shown is of. */
  const runName = computed(() => {
    const id = runOf.value
    return scans.value.find((scan) => scan.id === id)?.name ?? id
  })

  // The time, said again each second while a run goes.
  const now = ref(Date.now())
  let ticking: ReturnType<typeof setInterval> | undefined
  watch(
    () => shown.value === 'running',
    (running) => {
      clearInterval(ticking)
      now.value = Date.now()
      ticking = running ? setInterval(() => (now.value = Date.now()), TICK) : undefined
    },
    { immediate: true },
  )

  /**
   * How long the run has run, s: from its job's start, as its log says it, until now while it
   * runs; once it has ended, its job's own start and end, else its log's last line.
   */
  const elapsed = computed(() => {
    const done = job.value
    const began = msOf(done?.started) ?? msOf(told.value.startedAt)
    if (began === undefined) return undefined
    if (shown.value === 'running') return Math.max(0, (now.value - began) / 1_000)
    const end = msOf(done?.ended) ?? msOf(record.value?.log.at(-1)?.created)
    return end === undefined ? undefined : Math.max(0, (end - began) / 1_000)
  })

  /** The images taken, of how many where that is known. */
  const images = computed(() =>
    imagesOf(
      told.value,
      mine.value === undefined
        ? undefined
        : { frames: mine.value.entry.frames, planned: mine.value.entry.planned },
      output.value,
    ),
  )

  /** What its end says, once it has ended. */
  const end = computed(() => {
    const facts = ended.value
    if (facts === undefined) return undefined
    return endOf({
      ...facts,
      frames: mine.value?.entry.frames,
      took: told.value.took,
      returned: told.value.returned,
    })
  })

  /** The run's invocation told a new record: the one followed shows it. */
  function onUpdate(next: InvocationRecord): void {
    if (next.id === following.value?.id) record.value = next
  }

  /** The job IDs of runs the tab has shown or let go: the status's list of them picks none up. */
  const seen = new Set<string>()

  /** Follows `invocation`, a run of workflow `id`, to its end, showing it. */
  function follow(invocation: Invocation<ScanJob>, id: string): void {
    following.value = invocation
    runOf.value = id
    record.value = invocation.record
    ended.value = undefined
    details.value = undefined
    unread.value = undefined
    uncancelled.value = undefined
    cancelling.value = false
    said.value = undefined
    invocation.output().then(
      (done) => finish(invocation, { job: done }),
      (error: unknown) => {
        // Let go of, as the tab is gone: it goes on on the service.
        if (error instanceof ApiError && error.kind === 'aborted') return
        finish(invocation, { failure: failureOf(error) })
      },
    )
  }

  // Its job, once its log says it, is one the status's list doesn't pick up again.
  watch(
    () => told.value.job,
    (id) => {
      if (id !== undefined) seen.add(id)
    },
  )

  /** `invocation`'s run ended as `facts` say. */
  function finish(invocation: Invocation<ScanJob>, facts: EndFacts): void {
    if (following.value !== invocation) return
    record.value = invocation.record
    following.value = undefined
    cancelling.value = false
    if (facts.failure !== undefined && dataset.value === undefined) {
      // Refused, or stopped before its first image: there is nothing of it to show.
      const words = endOf(facts)
      record.value = undefined
      runOf.value = undefined
      said.value = { tone: toneOf(words), title: words.title, text: words.text }
      return
    }
    ended.value = facts
    void readDataset()
  }

  /** The dataset shown read again from the Gallery: its card, its frames and its state. */
  async function readDataset(): Promise<void> {
    const id = dataset.value
    const thing = gallery.value
    if (id === undefined || thing === undefined) return
    try {
      const found = await thing.run('details', { dataset: id })
      if (dataset.value !== id) return
      details.value = found
      unread.value = undefined
    } catch (error) {
      if (dataset.value === id) unread.value = messageOf(error)
    }
  }

  const rereader = new Rereader(readDataset)
  // The Gallery's changes to the dataset shown, followed while one is: its frames as they come,
  // and its end.
  watch(
    [() => things.thing(GALLERY), dataset],
    ([live, id], _, onCleanup) => {
      rereader.cancel()
      if (live === undefined || id === undefined) return
      void readDataset()
      onCleanup(
        live.onEvent('changed', ({ data }) => {
          if ((data as Partial<Changed> | null)?.dataset === id) rereader.changed()
        }),
      )
    },
    { immediate: true },
  )

  /** What holds the instrument now: undefined while it is free, or if the status can't say. */
  async function holder(): Promise<string | undefined> {
    try {
      return holderOf(readStatus(await statusThing.value?.read('status')))
    } catch {
      // The run itself waits its turn if the instrument is taken; the status is only asked first.
      return undefined
    }
  }

  /** Starts a run of the workflow chosen, as it is set, once the form's writes are done. */
  async function start(): Promise<void> {
    const id = chosen.value
    const thing = id === undefined ? undefined : thingFor(id)
    if (id === undefined || thing === undefined) return
    if (starting.value || following.value !== undefined) return
    starting.value = true
    said.value = undefined
    try {
      await settled()
      const held = await holder()
      if (held !== undefined) {
        said.value = {
          tone: 'warning',
          title: 'The microscope is busy',
          text: `${held} holds the instrument: start the scan once it has finished.`,
        }
        return
      }
      follow(await thing.invokeAction<ScanJob>('run', { settings: {} }, { onUpdate }), id)
    } catch (error) {
      const words = endOf({ failure: failureOf(error) })
      said.value = {
        tone: toneOf(words),
        title: words.ending === 'busy' ? words.title : 'The scan didn’t start',
        text: words.text,
      }
    } finally {
      starting.value = false
    }
  }

  /** Asks the service to cancel the run followed: it ends once it has stopped. */
  function cancel(): void {
    const invocation = following.value
    if (invocation === undefined || cancelling.value) return
    cancelling.value = true
    uncancelled.value = undefined
    invocation.cancel().catch((error: unknown) => {
      cancelling.value = false
      uncancelled.value = messageOf(error)
    })
  }

  let gone = false
  let picking = false
  let pickAgain = false

  /**
   * Follows a run going on the service, as another tab or a script started it, of one of the
   * workflows `kinds` names, while the form shows.
   */
  async function pickUp(kinds: readonly string[]): Promise<void> {
    if (gone || kinds.length === 0) return
    if (picking) {
      pickAgain = true
      return
    }
    picking = true
    try {
      let asked = kinds
      do {
        pickAgain = false
        for (const id of asked) {
          if (shown.value !== 'form' || gone) return
          const thing = thingFor(id)
          if (thing === undefined) continue
          const going = await thing.ongoing('run', { onUpdate })
          const free = shown.value === 'form' && !gone
          const first = free ? going[0] : undefined
          for (const one of going) if (one !== first) one.stop()
          if (first !== undefined) {
            follow(first as Invocation<ScanJob>, id)
            return
          }
        }
        // Asked again meanwhile: those the status lists now.
        asked = pickAgain ? listedKinds() : []
      } while (asked.length > 0)
    } catch {
      // None can be listed: none is picked up, and a new one can still start.
    } finally {
      picking = false
    }
  }

  /** The scan workflows whose jobs the status lists now. */
  function listedKinds(): string[] {
    const ids = new Set(scans.value.map((scan) => scan.id))
    const kinds = (instrument.status?.jobs ?? []).map((one) => one.kind)
    return [...new Set(kinds.filter((kind) => ids.has(kind)))]
  }

  // A scan's job the status lists that the tab hasn't seen while it showed its form: one started
  // elsewhere, picked up. While a run's end shows, it stays until the tab is set up again, as one
  // queued behind it is then picked up.
  watch(
    [() => instrument.status?.jobs, scans, shown],
    ([jobs, offered]) => {
      if (shown.value !== 'form') return
      const ids = new Set(offered.map((scan) => scan.id))
      const fresh = (jobs ?? []).filter((one) => ids.has(one.kind) && !seen.has(one.id))
      if (fresh.length === 0) return
      for (const one of fresh) seen.add(one.id)
      void pickUp([...new Set(fresh.map((one) => one.kind))])
    },
    { immediate: true },
  )

  /**
   * The run's end put away, and the form shown for another: a run the status listed meanwhile is
   * then picked up, as the form shows.
   */
  function again(): void {
    if (following.value !== undefined || starting.value) return
    record.value = undefined
    runOf.value = undefined
    ended.value = undefined
    details.value = undefined
    unread.value = undefined
  }

  onScopeDispose(() => {
    gone = true
    clearInterval(ticking)
    rereader.dispose()
    following.value?.stop()
  })

  return {
    /** The scan workflows offered, by name. */
    scans,
    /** Whether the workflows have been listed, and why they couldn't be, if they couldn't. */
    listed: computed(() => listed.value !== undefined),
    unlisted,
    /** The ID of the one shown in the form, and it. */
    chosen,
    workflow,
    choose,
    /** Lists the workflows again. */
    list,
    shown,
    record,
    runOf,
    runName,
    told,
    details: mine,
    images,
    elapsed,
    output,
    end,
    said,
    unread,
    uncancelled,
    cancelling,
    dataset,
    stitched,
    start,
    cancel,
    again,
    /** Puts away what is said beside the form. */
    dismiss: () => (said.value = undefined),
  }
}

/** The Slide Scan tab's run, as `useScanRun` gives it. */
export type ScanRun = ReturnType<typeof useScanRun>
