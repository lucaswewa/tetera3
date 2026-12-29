/**
 * A task's run (P3.09): one or more actions in order, each started through P1.10's client and
 * followed to its end, its progress told by its invocation's log, as a workflow's job tells it
 * (`25%, scanning: moving to field 4`); cancelled as a whole; and its end said, as P1.12's
 * buttons say theirs: done, with what the last workflow said it did; cancelled; refused while
 * another job holds the instrument, with why; or failed, with why. A run left, as its step is
 * closed, is cancelled on the service.
 */
import { computed, onScopeDispose, ref, shallowRef, type ComputedRef, type Ref } from 'vue'
import { ApiError, messageOf, type Invocation, type InvocationRecord } from '../../api'

/** How a run ended, as its notice says it. */
export interface Outcome {
  readonly tone: 'success' | 'info' | 'warning' | 'danger'
  readonly title: string
  readonly text?: string | undefined
}

/** What an action's start is given: told each record of its invocation as it is read. */
export interface Followed {
  readonly onUpdate: (record: InvocationRecord) => void
}

/** A step of a run: an action started, followed to its end, and its output given back. */
export type Step = <T>(
  doing: string,
  start: (followed: Followed) => Promise<Invocation<T>> | undefined,
) => Promise<T>

/** A task's run, as its step shows it. */
export interface Runner {
  /** Whether it is running. */
  readonly busy: Readonly<Ref<boolean>>
  /** What it is doing: its step's words. */
  readonly doing: Readonly<Ref<string | undefined>>
  /** The latest line of its step's log. */
  readonly line: Readonly<Ref<string | undefined>>
  /** How far its step has got, from 0 to 1, if its log says. */
  readonly fraction: ComputedRef<number | undefined>
  /** Whether its cancel has been asked for. */
  readonly cancelling: Readonly<Ref<boolean>>
  /** How its last run ended. */
  readonly outcome: Readonly<Ref<Outcome | undefined>>
  /**
   * Runs `work` as `title`: each of its steps an action. Its end is the outcome, the words
   * `work` gives back with it if it succeeds; whether it did is given back.
   */
  go(title: string, work: (step: Step) => Promise<string | undefined>): Promise<boolean>
  /** Cancels the run: its step on the service, and those after it. */
  cancel(): void
  /** Forgets how the last run ended. */
  dismiss(): void
}

/** The fraction a progress line leads with, `25%, …`; none if it leads with none. */
export function fractionOf(line: string | undefined): number | undefined {
  const percent = line === undefined ? null : /^(\d{1,3})%/.exec(line)
  return percent === null ? undefined : Math.min(Number(percent[1]), 100) / 100
}

/** What a workflow's job said it did: its result's summary, if its output is a job. */
export function summaryOf(job: unknown): string | undefined {
  if (typeof job !== 'object' || job === null) return undefined
  const result = (job as { result?: unknown }).result
  if (typeof result !== 'object' || result === null) return undefined
  const summary = (result as { summary?: unknown }).summary
  return typeof summary === 'string' && summary !== '' ? summary : undefined
}

/** What a workflow's job gave back: its result's output. */
export function outputOf(job: unknown): unknown {
  if (typeof job !== 'object' || job === null) return undefined
  const result = (job as { result?: unknown }).result
  if (typeof result !== 'object' || result === null) return undefined
  return (result as { output?: unknown }).output
}

/** The error for a run cancelled before its next step started. */
function cancelledError(): ApiError {
  return new ApiError('cancelled', 'the run was cancelled', { reason: 'cancelled' })
}

/** How a run of `title` that threw `error` ended. */
export function failed(title: string, error: unknown): Outcome {
  if (error instanceof ApiError && error.kind === 'cancelled') {
    return { tone: 'info', title: `${title}: cancelled` }
  }
  if (error instanceof ApiError && error.kind === 'busy') {
    return {
      tone: 'warning',
      title: 'The microscope is busy',
      text: `${title} didn’t start: ${messageOf(error)}`,
    }
  }
  return { tone: 'danger', title: `${title} failed`, text: messageOf(error) }
}

/** A runner for the calling component's step: what it runs is cancelled as it goes. */
export function useRunner(): Runner {
  const busy = ref(false)
  const doing = ref<string>()
  const line = ref<string>()
  const cancelling = ref(false)
  const outcome = shallowRef<Outcome>()
  let running: Invocation | undefined
  let cancelled = false

  const step: Step = async (words, start) => {
    if (cancelled) throw cancelledError()
    doing.value = words
    line.value = undefined
    const onUpdate = (record: InvocationRecord) => {
      line.value = record.log.at(-1)?.message ?? line.value
    }
    const invocation = await start({ onUpdate })
    if (invocation === undefined) throw new Error(`${words}: the microscope doesn’t serve it`)
    running = invocation as Invocation
    onUpdate(invocation.record)
    // Cancel was pressed as it started.
    if (cancelled) void invocation.cancel().catch(() => undefined)
    try {
      return await invocation.output()
    } finally {
      running = undefined
    }
  }

  async function go(
    title: string,
    work: (step: Step) => Promise<string | undefined>,
  ): Promise<boolean> {
    if (busy.value) return false
    busy.value = true
    cancelled = false
    cancelling.value = false
    outcome.value = undefined
    try {
      const said = await work(step)
      outcome.value = { tone: 'success', title: `${title}: done`, text: said }
      return true
    } catch (error) {
      outcome.value = failed(title, error)
      return false
    } finally {
      busy.value = false
      doing.value = undefined
      line.value = undefined
      cancelling.value = false
    }
  }

  function cancel(): void {
    if (!busy.value || cancelled) return
    cancelled = true
    cancelling.value = true
    void running?.cancel().catch(() => undefined)
  }

  // Its step closed, its run is cancelled on the service: nothing is left moving the instrument.
  onScopeDispose(() => {
    cancelled = true
    const left = running
    if (left !== undefined) void left.cancel().catch(() => undefined)
    left?.stop()
  })

  return {
    busy,
    doing,
    line,
    fraction: computed(() => fractionOf(line.value)),
    cancelling,
    outcome,
    go,
    cancel,
    dismiss: () => (outcome.value = undefined),
  }
}
