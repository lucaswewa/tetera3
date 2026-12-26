// Power's two steps, and what the Power tab makes of the service's answers (P2.18), after
// Tetera's `web/src/api/power.ts` and `web/src/features/power/power.ts` at `407aeb6`: an action
// asked for, then confirmed with the request's token, once, within the time the service gives;
// the seconds left to confirm; what an action came to, its outcome or its refusal in the service's
// words; and the output worth showing. Pure but for the two calls, so it is tested without a page.
//
// The `power` Thing is P2.16's (ADR-0032). A hardware job queued or running refuses an action as
// `busy`, naming the job, unless the request is forced; restarting the service is unavailable on
// a server that isn't the service, and the actions say why.
import { ApiError, type InputOf, type OutputOf, type TypedThing, type ValueOf } from '../../api'

/** A power action. */
export type PowerAction = InputOf<'power', 'request'>['action']

/** The actions as the service lists them, and whether it makes every request a dry run. */
export type PowerActions = ValueOf<'power', 'actions'>

/** One action as the service lists it: what it does, its commands, and why it can't be asked. */
export type ActionInfo = PowerActions['actions'][number]

/** A request, waiting for its confirmation. */
export type PowerRequest = OutputOf<'power', 'request'>

/** A confirmed request's end: what it ran, or would have, and what each command said. */
export type PowerOutcome = OutputOf<'power', 'confirm'>

/** The `power` Thing, as the tab uses it. */
export type Power = TypedThing<'power'>

/** The actions, in the order the service lists them. */
export const ACTIONS: readonly PowerAction[] = ['restart_service', 'reboot', 'shutdown']

/** What the tab calls an action: its heading, its button, its dialog's title and its confirmation. */
export interface ActionWords {
  readonly name: string
  readonly ask: string
  readonly question: string
  readonly confirm: string
}

/** Each action's words. */
export const WORDS: Readonly<Record<PowerAction, ActionWords>> = {
  restart_service: {
    name: 'Restart the service',
    ask: 'Restart the service…',
    question: 'Restart Tetera’s service?',
    confirm: 'Restart the service',
  },
  reboot: {
    name: 'Reboot the PC',
    ask: 'Reboot the PC…',
    question: 'Reboot the PC?',
    confirm: 'Reboot',
  },
  shutdown: {
    name: 'Shut the PC down',
    ask: 'Shut the PC down…',
    question: 'Shut the PC down?',
    confirm: 'Shut down',
  },
}

/** The actions after which the service comes back by itself, and the app with it. */
export const RESTARTS: readonly PowerAction[] = ['restart_service']

/** How an action is asked for. */
export interface Asking {
  /** A dry run, which runs nothing: the service may make every request one anyway. */
  readonly dryRun?: boolean
  /** Asked while a hardware job is queued or running, which would otherwise refuse it. */
  readonly force?: boolean
}

/** Asks `power` for `action`: the request to confirm. A service that makes every request a dry
 * run says so in it. */
export function askPower(
  power: Power,
  action: PowerAction,
  { dryRun = false, force = false }: Asking = {},
): Promise<PowerRequest> {
  return power.run('request', { action, dry_run: dryRun, force })
}

/** Confirms `request`, by its token: what it ran, or would have. */
export function confirmPower(power: Power, request: PowerRequest): Promise<PowerOutcome> {
  return power.run('confirm', { token: request.token })
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

const isAction = (value: unknown): value is PowerAction =>
  typeof value === 'string' && (ACTIONS as readonly string[]).includes(value)

const strings = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every((one) => typeof one === 'string')

/**
 * `value` read as the actions, as far as the tab shows them: each action's name, what it does,
 * its commands and why it is unavailable, if it is; whether every request is a dry run, and how
 * long a request waits. Undefined for anything not of that shape.
 */
export function readActions(value: unknown): PowerActions | undefined {
  if (!isRecord(value) || typeof value.dry_run !== 'boolean') return undefined
  const { confirm_within_s: within, actions } = value
  if (typeof within !== 'number' || !Number.isFinite(within) || within <= 0) return undefined
  if (!Array.isArray(actions)) return undefined
  const shaped = (one: unknown) =>
    isRecord(one) &&
    isAction(one.action) &&
    typeof one.what === 'string' &&
    strings(one.commands) &&
    (one.unavailable == null || typeof one.unavailable === 'string')
  if (!actions.every(shaped)) return undefined
  return value as PowerActions
}

/**
 * The whole seconds left to confirm a request answered at `asked`, which waits `within` s, at
 * `now`, both on the page's clock in ms: none once its time is up.
 */
export function secondsLeft(asked: number, within: number, now: number): number {
  return Math.max(0, Math.ceil(within - (now - asked) / 1_000))
}

/**
 * What an action came to: its outcome; or its refusal in the service's words, and whether a
 * hardware job refused it, which *Force it* asks past; or, for a restart, the service gone
 * before it answered, as it restarts.
 */
export type End =
  | { readonly outcome: PowerOutcome }
  | { readonly refused: string; readonly forJob: boolean }
  | { readonly gone: true }

/** Whether `error` is a refusal for a hardware job queued or running, which *force* asks past:
 * the `power` Thing's only refusal that is `busy`, as its actions never take the lock. */
export const refusedForJob = (error: unknown): boolean =>
  error instanceof ApiError && error.reason === 'busy'

/**
 * What follows the service's own words in a refusal that is `busy`: teta-wot's of its lock, as
 * tetera-api-core answers anything busy as teta-wot's lock taken (ADR-0021). No power action takes
 * the lock, so it would mislead: a hardware job refused it.
 */
export const LOCK_SAID = ': The global lock could not be acquired.'

/** The service's words in `message`, without the kind that leads them, `busy: `, nor teta-wot's
 * of its lock after them. */
export function wordsOf(message: string): string {
  const words = message.replace(/^[a-z_]+: /, '')
  return words.endsWith(LOCK_SAID) ? words.slice(0, -LOCK_SAID.length) : words
}

/** `text`, the service's words, as a sentence: begun with a capital, and ended. */
export function sentenceOf(text: string): string {
  const trimmed = text.trim()
  if (trimmed === '') return trimmed
  const begun = trimmed.charAt(0).toUpperCase() + trimmed.slice(1)
  return /[.!?…]$/.test(begun) ? begun : `${begun}.`
}

/** `error` as an action's refusal. */
export function refusal(error: unknown): End {
  const message = error instanceof Error ? error.message : String(error)
  return { refused: wordsOf(message), forJob: refusedForJob(error) }
}

/**
 * Whether `error`, a restart's confirmation's, says the service went before its answer was
 * read, as it restarts: no answer, or none in time, or a 5xx; or, once it was back, the
 * invocation gone with the run that kept it. The `power` Thing's own refusals end the
 * invocation, and are none of these.
 */
export function wentAway(error: unknown): boolean {
  if (!(error instanceof ApiError)) return false
  if (error.kind === 'network' || error.kind === 'timeout' || error.kind === 'server') return true
  return error.kind === 'refused' && error.status === 404
}

/** The output of an outcome's commands worth showing: those that said something, trimmed. */
export const said = (outcome: PowerOutcome): string[] =>
  outcome.output.map((one) => one.trim()).filter((one) => one !== '')

/** The words for an outcome of `action`, confirmed. */
export function done(action: PowerAction, outcome: PowerOutcome): string {
  if (outcome.dry_run) return 'Done as a dry run: the service logged the commands, and ran none.'
  switch (action) {
    case 'restart_service':
      return 'Confirmed: Tetera’s service stops, then starts again.'
    case 'reboot':
      return 'Confirmed: the PC reboots in a few seconds.'
    case 'shutdown':
      return 'Confirmed: the PC shuts down in a few seconds. Someone must switch it on again.'
  }
}
