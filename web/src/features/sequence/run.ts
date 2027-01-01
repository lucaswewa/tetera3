/**
 * The Sequence tab's run (P4.08), after microscope's `useSequence` in
 * `web/src/sequence/sequence.ts`: a run of the `sequence` workflow started, followed, cancelled
 * and ended, and one started elsewhere picked up.
 *
 * - **Started** as it is set, its settings kept (ADR-0014): the form's writes done first, then,
 *   as the Control tab's autofocus does, the instrument's status asked whether another job holds
 *   it, which is said rather than queued behind.
 * - **Followed** by its invocation (ADR-0022), whose log tells its job, its progress and its
 *   dataset, kept as it is read, as the log's first lines go from a long run's record; the dataset,
 *   once it is made, read from the Gallery (P1.19) as the Gallery tells its changes: its card, its
 *   metadata and its newest frame that has a preview.
 * - **Timed** from the service's own times, in UTC: its job's start as its log says it, then its
 *   sequence's as its dataset's metadata does; by the browser's clock, which on the instrument's
 *   own laptop is the service's.
 * - **Picked up**, a run started in another tab or through the API: one going as the tab opens,
 *   and one the status lists later, while the tab shows its form.
 * - **Ended**: how it came out, until the tab is set up for another. A run that made no dataset,
 *   refused or cancelled before its first frame, is said beside the form instead.
 *
 * Gone from the page, the tab stops following its run, which goes on on the service: shown again,
 * the tab picks it up.
 */
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import {
  ApiError,
  messageOf,
  useThing,
  useThingsStore,
  type Invocation,
  type InvocationRecord,
} from '../../api'
import { settled } from '../../server-ui'
import { Rereader, type Changed, type Details, type FrameItem } from '../gallery'
import { readStatus, useInstrumentStatus } from '../status'
import {
  GALLERY,
  SEQUENCE,
  endOf,
  holderOf,
  outputOf,
  readLog,
  readMetadata,
  standingOf,
  type EndFacts,
  type EndSaid,
  type SequenceJob,
  type Told,
} from './sequence'

/** How often the times shown are said again while a run goes, ms. */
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
function failureOf(error: unknown): NonNullable<EndFacts['failure']> {
  const message = messageOf(error)
  if (error instanceof ApiError && error.kind === 'cancelled') return { kind: 'cancelled', message }
  if (error instanceof ApiError && error.kind === 'busy') return { kind: 'busy', message }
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
      return 'warning'
    case 'failed':
      return 'danger'
  }
}

/** The Sequence tab's run, while the calling component lasts. */
export function useSequenceRun() {
  const sequence = useThing(SEQUENCE)
  const gallery = useThing(GALLERY)
  const statusThing = useThing('status')
  const things = useThingsStore()
  const instrument = useInstrumentStatus()

  /** The run shown, as its invocation last said it: from its start until the tab is set up again. */
  const record = shallowRef<InvocationRecord>()
  /** Its invocation, while it is followed. */
  const following = shallowRef<Invocation<SequenceJob>>()
  /** Start pressed, until its run has begun, or was refused. */
  const starting = ref(false)
  /** Cancel pressed, until the run has ended. */
  const cancelling = ref(false)
  /** How it ended, once it has. */
  const ended = shallowRef<EndFacts>()
  /** Its dataset, as the Gallery last said it. */
  const details = shallowRef<Details>()
  /** Its newest frame that has a preview. */
  const latest = shallowRef<FrameItem>()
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
  const output = computed(() => outputOf(ended.value?.job))
  const dataset = computed(() => told.value.dataset ?? output.value?.dataset)
  const metadata = computed(() => readMetadata(details.value?.spec.metadata))
  const shown = computed<Shown>(() => {
    if (starting.value) return 'starting'
    if (ended.value !== undefined) return 'ended'
    return record.value === undefined ? 'form' : 'running'
  })

  // The times, said again each second while a run goes.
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

  /** When the run began, in ms since the epoch: its sequence's start, or before it its job's. */
  const began = computed(() => {
    const at = metadata.value?.started ?? told.value.startedAt
    const parsed = at === undefined ? Number.NaN : Date.parse(at)
    return Number.isNaN(parsed) ? undefined : parsed
  })

  /**
   * Where the run stands: its points, those taken and skipped, and its times; once it has ended,
   * its points as its job counted them, as its progress doesn't count the last points it skips.
   */
  const standing = computed(() => {
    const live = standingOf(told.value, metadata.value, now.value, began.value)
    const counted = output.value
    if (counted === undefined) return live
    return {
      ...live,
      points: counted.points,
      taken: counted.frames,
      skipped: counted.skipped.length,
    }
  })

  /** How long the run ran, once it has ended, s: its job's count, else its dataset's times. */
  const ran = computed(() => {
    if (output.value !== undefined) return output.value.ran_ms / 1_000
    const finished = details.value?.dataset.finished
    const started = metadata.value?.started
    if (finished === undefined || finished === null || started === undefined) return undefined
    const seconds = (Date.parse(finished) - Date.parse(started)) / 1_000
    return Number.isNaN(seconds) ? undefined : Math.max(0, seconds)
  })

  /** What its end says, once it has ended. */
  const end = computed(() => {
    const facts = ended.value
    if (facts === undefined) return undefined
    return endOf({ ...facts, dataset: details.value?.dataset })
  })

  /** The run's invocation told a new record: the one followed shows it. */
  function onUpdate(next: InvocationRecord): void {
    if (next.id === following.value?.id) record.value = next
  }

  /** Follows `invocation` to its end, showing it. */
  function follow(invocation: Invocation<SequenceJob>): void {
    following.value = invocation
    record.value = invocation.record
    ended.value = undefined
    details.value = undefined
    latest.value = undefined
    unread.value = undefined
    uncancelled.value = undefined
    cancelling.value = false
    said.value = undefined
    invocation.output().then(
      (job) => finish(invocation, { job }),
      (error: unknown) => {
        // Let go of, as the tab is gone: it goes on on the service.
        if (error instanceof ApiError && error.kind === 'aborted') return
        finish(invocation, { failure: failureOf(error) })
      },
    )
  }

  /** `invocation`'s run ended as `facts` say. */
  function finish(invocation: Invocation<SequenceJob>, facts: EndFacts): void {
    if (following.value !== invocation) return
    record.value = invocation.record
    following.value = undefined
    cancelling.value = false
    if (facts.failure !== undefined && dataset.value === undefined) {
      // Refused, or stopped before its first frame: there is nothing of it to show.
      const words = endOf(facts)
      record.value = undefined
      said.value = { tone: toneOf(words), title: words.title, text: words.text }
      return
    }
    ended.value = facts
    void readDataset()
  }

  /** The dataset shown read again from the Gallery: its card and metadata, and its newest preview. */
  async function readDataset(): Promise<void> {
    const id = dataset.value
    const thing = gallery.value
    if (id === undefined || thing === undefined) return
    try {
      const found = await thing.run('details', { dataset: id })
      if (dataset.value !== id) return
      details.value = found
      unread.value = undefined
      const frames = found.entry.frames
      if (frames === 0) return
      // The newest may not have its preview yet: the one before it shows until it does.
      const from = Math.max(0, frames - 2)
      const items = await thing.run('frames', { dataset: id, from, count: frames - from })
      if (dataset.value !== id) return
      const newest = [...items].reverse().find((item) => typeof item.preview === 'string')
      if (newest !== undefined) latest.value = newest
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

  /** Starts a run as the sequence is set, once the form's writes are done. */
  async function start(): Promise<void> {
    const workflow = sequence.value
    if (workflow === undefined || starting.value || following.value !== undefined) return
    starting.value = true
    said.value = undefined
    try {
      await settled()
      const held = await holder()
      if (held !== undefined) {
        said.value = {
          tone: 'warning',
          title: 'The microscope is busy',
          text: `${held} holds the instrument: start the sequence once it has finished.`,
        }
        return
      }
      follow(await workflow.invoke('run', { settings: {} }, { onUpdate }))
    } catch (error) {
      const words = endOf({ failure: failureOf(error) })
      said.value = {
        tone: toneOf(words),
        title: words.ending === 'busy' ? words.title : 'The sequence didn’t start',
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

  /** The run's end put away, and the form shown for another, unless a run is going: then that. */
  function again(): void {
    if (following.value !== undefined || starting.value) return
    record.value = undefined
    ended.value = undefined
    details.value = undefined
    latest.value = undefined
    unread.value = undefined
    void pickUp()
  }

  let gone = false
  let picking = false
  let pickAgain = false

  /** Follows a run going on the service, as another tab or a script started it, while the form shows. */
  async function pickUp(): Promise<void> {
    const workflow = sequence.value
    if (workflow === undefined || gone) return
    if (picking) {
      pickAgain = true
      return
    }
    picking = true
    try {
      do {
        pickAgain = false
        if (shown.value !== 'form') return
        const going = await workflow.thing.ongoing('run', { onUpdate })
        const free = shown.value === 'form' && !gone
        const first = free ? going[0] : undefined
        for (const one of going) if (one !== first) one.stop()
        if (first !== undefined) follow(first as Invocation<SequenceJob>)
      } while (pickAgain)
    } catch {
      // None can be listed: none is picked up, and a new one can still start.
    } finally {
      picking = false
    }
  }

  watch(
    sequence,
    (thing) => {
      if (thing !== undefined) void pickUp()
    },
    { immediate: true },
  )

  // A sequence's job the status lists that the tab hasn't seen while it showed its form: one
  // started elsewhere, picked up. While a run's end shows, it stays until the tab is set up again,
  // as one queued behind it is then picked up.
  const seen = new Set<string>()
  watch(
    () => instrument.status?.jobs,
    (jobs) => {
      if (shown.value !== 'form') return
      const fresh = (jobs ?? []).filter((job) => job.kind === SEQUENCE && !seen.has(job.id))
      if (fresh.length === 0) return
      for (const job of fresh) seen.add(job.id)
      void pickUp()
    },
    { immediate: true },
  )

  onScopeDispose(() => {
    gone = true
    clearInterval(ticking)
    rereader.dispose()
    following.value?.stop()
  })

  return {
    /** The workflow's Thing, while the service describes it. */
    sequence,
    shown,
    record,
    told,
    details,
    metadata,
    latest,
    standing,
    ran,
    end,
    said,
    unread,
    uncancelled,
    cancelling,
    dataset,
    start,
    cancel,
    again,
    /** Puts away what is said beside the form. */
    dismiss: () => (said.value = undefined),
  }
}

/** The Sequence tab's run, as `useSequenceRun` gives it. */
export type SequenceRun = ReturnType<typeof useSequenceRun>
