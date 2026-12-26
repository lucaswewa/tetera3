/**
 * The service's restart, offered by Settings › Extensions (P2.17), after Tetera's
 * `RestartBanner.vue`. A package's change waits for the next start, so the section offers the
 * restart beside what waits for it. It goes through the `power` Thing (P2.16) by the client, in
 * its two steps, as the Power tab asks for its actions: `request`, which answers with a token and
 * the commands it will run, then `confirm`, with the token, within 30 s.
 *
 * Power's `actions` says whether the restart can be asked for on this server, and why not: a
 * server run in a console isn't the service, and can't restart itself. With power's dry run,
 * nothing is run, and the outcome says so. A restart that goes ahead starts a command that stops
 * the server and starts it again, so `confirm` may answer, or the server may be gone before it
 * can: either way the restart is under way, and the connection comes back with the service.
 */
import { ApiError, type OutputOf, type TypedThing, type ValueOf } from '../../api'

/** The power Thing. */
export const POWER = 'power'

/** The power action that restarts the service. */
export const RESTART = 'restart_service'

/** What power says of its actions. */
export type PowerActions = ValueOf<'power', 'actions'>

/** A restart confirmed, as power answers. */
export type Outcome = OutputOf<'power', 'confirm'>

/** What the section offers of the restart. */
export type Offer =
  | {
      readonly can: true
      /** What it does, in power's words. */
      readonly what: string
      /** The commands it runs. */
      readonly commands: readonly string[]
      /** Whether every request is a dry run, which runs nothing. */
      readonly dryRun: boolean
    }
  | {
      readonly can: false
      /** Why it can't be asked for here, in power's words. */
      readonly why: string
    }

/** What power offers of the restart, as its `actions` says, if it says anything of it. */
export function offerOf(actions: PowerActions | undefined): Offer | undefined {
  const restart = actions?.actions.find((one) => one.action === RESTART)
  if (actions === undefined || restart === undefined) return undefined
  const why = restart.unavailable
  if (why !== null && why !== undefined && why !== '') return { can: false, why }
  return { can: true, what: restart.what, commands: restart.commands, dryRun: actions.dry_run }
}

/** How a restart asked for went: under way, or a dry run, which ran nothing. */
export type Restarted =
  | { readonly kind: 'restarting' }
  | { readonly kind: 'dry-run'; readonly commands: readonly string[] }

/** Whether `error` is no answer at all: the server gone, as a restart takes it. */
function unanswered(error: unknown): boolean {
  return error instanceof ApiError && (error.kind === 'network' || error.kind === 'timeout')
}

/**
 * Restarts the service through `power`: requested, then confirmed with the request's token. A
 * refusal, as busy while a hardware job runs, throws the `ApiError` with power's words. No answer
 * to the confirmation is the restart under way; no answer to the request is an error, as nothing
 * was confirmed.
 */
export async function restartService(power: TypedThing<'power'>): Promise<Restarted> {
  const request = await power.run('request', { action: RESTART, dry_run: false, force: false })
  let outcome: Outcome
  try {
    outcome = await power.run('confirm', { token: request.token })
  } catch (error) {
    if (unanswered(error)) return { kind: 'restarting' }
    throw error
  }
  return outcome.dry_run ? { kind: 'dry-run', commands: outcome.commands } : { kind: 'restarting' }
}
