/**
 * Autofocus from the Control tab (P3.10): a run of P3.03's `autofocus` workflow with nothing set
 * for the run alone, so as it is set (ADR-0042). Its run's log tells the job's progress, a line
 * as it changes; its job's summary says where it found the focus. Jobs wait their turn for the
 * instrument, so the tab asks the `status` Thing (P1.18) first whether another holds it, and
 * says which rather than queue behind it. Pure, so it is tested without a page.
 */
import type { InvocationRecord, OutputOf } from '../../api'
import type { Status } from '../status'

/** The autofocus workflow's Thing. */
export const AUTOFOCUS = 'autofocus'

/** Its run's job, as `run` ends with it. */
export type AutofocusJob = OutputOf<'autofocus', 'run'>

/** What the shortcut and the button are called. */
export const AUTOFOCUS_LABEL = 'Autofocus'

/**
 * The job that holds the instrument, for people: the lock's holder where a job holds it, else a
 * job that runs; undefined while it is free. An action outside any job, such as a move, holds it
 * for a moment: an autofocus asked then waits its turn, rather than be refused for a lock that
 * goes a moment later, as a key pressed as a move ends was in Checkpoint C (P4.10). The Slide
 * Scan tab's start counts the holder so (P4.07).
 */
export function heldBy(status: Status | undefined): string | undefined {
  if (status === undefined) return undefined
  const holder = status.lock.holder
  if (holder !== null && holder !== undefined && holder.claim.work.type === 'job') {
    return holder.claim.title
  }
  return status.jobs.find((job) => job.state === 'running')?.title
}

/**
 * How far a run has got, as its log last said: its latest line of the job's progress. The
 * service's own lines, of the job starting or stopping and of what it made, say nothing of that,
 * and are passed by.
 */
export function progressOf(record: InvocationRecord): string | undefined {
  for (let i = record.log.length - 1; i >= 0; i -= 1) {
    const message = record.log[i]?.message
    if (typeof message === 'string' && message !== '' && !SERVICE_LINE.test(message)) {
      return message
    }
  }
  return undefined
}

/** The service's own lines in a run's log (`tetera-api-core`'s `workflow.rs`). */
const SERVICE_LINE = /^(job \S+ |it made dataset |it attached artifact )/

/** What `message`, of a failure, says, without the kind of error the service leads it with. */
export function plainly(message: string): string {
  return message.replace(
    /^(invalid_argument|not_found|busy|hardware|timeout|cancelled|internal): /,
    '',
  )
}

/** What a run that ended well says: its job's summary, or that it focused. */
export function focusedSaid(job: AutofocusJob | undefined): string {
  const summary = job?.result?.summary
  return summary === undefined || summary === '' ? 'The stage is in focus.' : `${summary}.`
}
