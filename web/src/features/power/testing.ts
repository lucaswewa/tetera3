// P2.16's `power` Thing, faked, for the Power tab's unit tests (P2.18), after Tetera's
// `web/test/power.ts` at `407aeb6`, on P1.10's fake service (src/api/testing.ts): its actions,
// made dry runs by the service or not, and restarting unavailable, as on a server that isn't the
// service; a request refused while a hardware job is queued or running, unless forced, and its
// confirmation too; each request kept, its token confirmed once; each refusal in the service's
// words, as an invocation ended in error says them; a confirmation whose answer is held, or left
// running, or lost as the service goes; and `system`'s `started`, which a new run says anew.
import { createPinia, setActivePinia } from 'pinia'
import { createApp, defineComponent, h, type Component } from 'vue'
import {
  Client,
  TypedThing,
  consume,
  provideClient,
  useConnectionStore,
  type InputOf,
} from '../../api'
import {
  ROOT,
  describeThing,
  fakeServer,
  invocationRecord,
  json,
  problem,
  type FakeServer,
  type FakeThing,
  type Received,
} from '../../api/testing'
import type { ActionInfo, Power, PowerAction, PowerOutcome, PowerRequest } from './power'

/** Each action's words and commands, as P2.16 lists them on Windows. */
export const LISTED: readonly ActionInfo[] = [
  {
    action: 'restart_service',
    what: "Restarts Tetera's service: unfinished work is cancelled, and it is back in seconds",
    commands: [
      'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoLogo -NoProfile ' +
        '-NonInteractive -Command "Restart-Service -Name Tetera -Force"',
    ],
  },
  {
    action: 'reboot',
    what: 'Reboots the PC, and with it the service: unfinished work is cancelled',
    commands: ['C:\\Windows\\System32\\shutdown.exe /r /t 5 /d p:0:0 /c "Tetera: the PC restarts"'],
  },
  {
    action: 'shutdown',
    what: 'Shuts the PC down: someone must switch it on again',
    commands: [
      'C:\\Windows\\System32\\shutdown.exe /s /t 5 /d p:0:0 /c "Tetera: the PC shuts down"',
    ],
  },
]

/** Why restarting is unavailable on a server that isn't the service, as P2.16 says it. */
export const IN_A_CONSOLE =
  'the server runs in a console, not as the service `Tetera`, which isn’t installed: restart ' +
  'it where it runs'

/** When the first run started, as `system` says it. */
export const FIRST_RUN = '2026-12-23T09:00:00Z'

/** A request as the fake keeps it. */
interface Kept {
  readonly action: PowerAction
  readonly dryRun: boolean
  readonly force: boolean
}

/** The fake's two actions, and what a test holds of them. */
type Step = 'request' | 'confirm'

/** The fake service, with P2.16's `power` and P1.18's `system`, as the Power tab's tests drive it. */
export class PowerThings {
  readonly server: FakeServer
  readonly client: Client
  /** Whether the service makes every request a dry run. */
  dryRun = false
  /** How long a request waits for its confirmation, s. */
  within = 30
  /** The hardware jobs queued or running, as a refusal names them. */
  jobs: string[] = []
  /** Why restarting the service is unavailable, if it is. */
  unavailable: string | undefined = undefined
  /** Why the actions can't be read, if they can't. */
  unread: string | undefined = undefined
  /** Why the next confirmation is refused, if it is, beyond a job. */
  refusesConfirm: string | undefined = undefined
  /** Whether the next confirmation is lost as the service goes, before it answers. */
  confirmGone = false
  /** Whether the next confirmation is taken and left running: its answer is polled for. */
  confirmRunning = false
  /** Each command's output, for a confirmation that runs. */
  output: string[] = ['started as process 4242: the service `Tetera` stops, then starts again']
  /** When the service's run started, as `system` says it. */
  started = FIRST_RUN
  /** Whether `power` is served: a service without it offers no power actions. */
  servePower = true
  /** Whether `system` is served: without it, the start can't be read. */
  serveSystem = true
  /** Each request and confirmation sent, in order, with its input. */
  readonly sent: [Step, unknown][] = []
  /** The requests made, by token. */
  readonly #requests = new Map<string, Kept>()
  readonly #held = new Map<string, Promise<void>>()
  #invocations = 0
  /** The invocations this run keeps, by ID. */
  readonly #kept = new Set<string>()

  constructor() {
    this.server = fakeServer({
      'GET /api/v1/things/': () =>
        json(Object.fromEntries(this.#names().map((n) => [n, `${ROOT}${n}/`]))),
      'GET /api/v1/thing_descriptions/': () =>
        json(Object.fromEntries(this.#names().map((n) => [n, describeThing(n, DESCRIBED[n])]))),
      'GET /api/v1/power/actions': async () => {
        await this.#release('actions')
        if (this.unread !== undefined) return problem(500, 'Internal Server Error', this.unread)
        return json({
          dry_run: this.dryRun,
          confirm_within_s: this.within,
          actions: LISTED.map((one) => ({
            ...one,
            unavailable: one.action === 'restart_service' ? (this.unavailable ?? null) : null,
          })),
        })
      },
      'GET /api/v1/system/started': async () => {
        await this.#release('started')
        return json(this.started)
      },
      'POST /api/v1/power/request': (request) => this.#request(request),
      'POST /api/v1/power/confirm': (request) => this.#confirm(request),
    })
    this.client = new Client({ root: ROOT, fetch: this.server.fetch })
  }

  /**
   * Holds the answer to the next read of `actions` or `started`, or to the next `request` or
   * `confirm`, until the function returned is called.
   */
  hold(what: 'actions' | 'started' | Step): () => void {
    let release = () => {}
    this.#held.set(what, new Promise<void>((resolve) => (release = resolve)))
    return () => release()
  }

  /** The inputs of each `step` sent, in order. */
  inputs<S extends Step>(step: S): InputOf<'power', S>[] {
    return this.sent
      .filter(([one]) => one === step)
      .map(([, input]) => input as InputOf<'power', S>)
  }

  /** How many times `path`, under the API such as `power/actions`, was read. */
  reads(path: string): number {
    return this.server.requests(`GET /api/v1/${path}`).length
  }

  /**
   * A new run of the service: started at `started`, keeping no request nor invocation of the run
   * before, as a service that restarted keeps none.
   */
  newRun(started = '2026-12-23T11:00:00Z'): void {
    this.started = started
    this.#requests.clear()
    for (const id of this.#kept) this.server.routes.delete(`GET /api/v1/action_invocations/${id}`)
    this.#kept.clear()
  }

  #names(): ('power' | 'system')[] {
    return [
      ...(this.servePower ? (['power'] as const) : []),
      ...(this.serveSystem ? (['system'] as const) : []),
    ]
  }

  /** Waits for the answer to `what` held, if it is. */
  async #release(what: string): Promise<void> {
    const held = this.#held.get(what)
    this.#held.delete(what)
    await held
  }

  /** The refusal the jobs make of `action`, unless there are none: as the service answers it,
   * teta-wot's words of its lock after P2.16's. */
  #refusedFor(action: PowerAction): string | undefined {
    if (this.jobs.length === 0) return undefined
    const one = this.jobs.length === 1
    return (
      `busy: ${action} is refused while ${one ? 'a hardware job is' : 'hardware jobs are'} ` +
      `queued or running: ${this.jobs.join(', ')}. Wait for ${one ? 'it' : 'them'} to end, ` +
      `cancel ${one ? 'it' : 'them'}, or force the action: The global lock could not be acquired.`
    )
  }

  /** An invocation's record, answered as teta-wot answers the action's POST: its output, or its
   * refusal, as the action ended in error; or, `running`, its answer polled for. */
  #answer(
    step: Step,
    input: unknown,
    end: { output: unknown } | { refused: string } | { running: () => unknown },
  ): Response {
    this.#invocations += 1
    const id = `00000000-0000-4000-8000-${String(this.#invocations).padStart(12, '0')}`
    const parts = { thing: 'power', actionName: step, input }
    if ('running' in end) {
      this.#kept.add(id)
      this.server.routes.set(`GET /api/v1/action_invocations/${id}`, () =>
        json(invocationRecord(id, 'completed', { ...parts, output: end.running() })),
      )
      return json(invocationRecord(id, 'running', parts), 201)
    }
    if ('output' in end) {
      return json(invocationRecord(id, 'completed', { ...parts, output: end.output }), 201)
    }
    // As tetera-api-core answers an action's error (ADR-0021): busy as teta-wot's lock taken.
    const busy = end.refused.startsWith('busy: ')
    const error = busy
      ? { type: null, title: 'GlobalLockBusyError', status: 409, detail: end.refused }
      : { type: null, title: 'Error', status: 500, detail: end.refused }
    return json(invocationRecord(id, 'error', { ...parts, error }), 201)
  }

  async #request(request: Received): Promise<Response> {
    const input = JSON.parse(request.body ?? '{}') as InputOf<'power', 'request'>
    this.sent.push(['request', input])
    await this.#release('request')
    const { action, dry_run: dryRun, force } = input
    if (action === 'restart_service' && this.unavailable !== undefined) {
      return this.#answer('request', input, {
        refused: `invalid_argument: restart_service is unavailable: ${this.unavailable}`,
      })
    }
    const refused = force ? undefined : this.#refusedFor(action)
    if (refused !== undefined) return this.#answer('request', input, { refused })
    const token = `token-${this.sent.length}`
    const kept = { action, dryRun: dryRun || this.dryRun, force }
    this.#requests.set(token, kept)
    const output: PowerRequest = {
      token,
      action,
      dry_run: kept.dryRun,
      commands: commandsOf(action),
      expires: '2026-12-23T09:00:30Z',
    }
    return this.#answer('request', input, { output })
  }

  async #confirm(request: Received): Promise<Response> {
    const input = JSON.parse(request.body ?? '{}') as InputOf<'power', 'confirm'>
    this.sent.push(['confirm', input])
    await this.#release('confirm')
    const { token } = input
    const asked = this.#requests.get(token)
    this.#requests.delete(token)
    if (this.confirmGone) {
      this.confirmGone = false
      throw new TypeError('Failed to fetch')
    }
    const refusal = this.refusesConfirm
    this.refusesConfirm = undefined
    if (asked === undefined) {
      return this.#answer('confirm', input, {
        refused:
          `not_found: no request waits for the token "${token}": it was confirmed already, it ` +
          'expired 30 s after it was made, or there was none; request again',
      })
    }
    if (refusal !== undefined) return this.#answer('confirm', input, { refused: refusal })
    const refused = asked.force ? undefined : this.#refusedFor(asked.action)
    if (refused !== undefined) return this.#answer('confirm', input, { refused })
    const outcome: PowerOutcome = {
      action: asked.action,
      dry_run: asked.dryRun,
      commands: commandsOf(asked.action),
      output: asked.dryRun ? [] : this.output,
    }
    if (this.confirmRunning) {
      this.confirmRunning = false
      return this.#answer('confirm', input, { running: () => outcome })
    }
    return this.#answer('confirm', input, { output: outcome })
  }
}

/** The commands of `action`, as listed. */
export function commandsOf(action: PowerAction): string[] {
  return [...(LISTED.find((one) => one.action === action)?.commands ?? [])]
}

/** Each Thing's affordances, as P2.16 and P1.18 declare them, in part. */
const DESCRIBED: Readonly<Record<'power' | 'system', FakeThing>> = {
  power: {
    properties: { actions: { type: 'object', readOnly: true } },
    actions: {
      request: { input: { type: 'object' }, output: { type: 'object' } },
      confirm: { input: { type: 'object' }, output: { type: 'object' } },
    },
  },
  system: { properties: { started: { type: 'string', readOnly: true } } },
}

/** The `power` Thing of `service`, as a page has it, without the connection. */
export function powerOf(service: PowerThings): Power {
  const td = describeThing('power', DESCRIBED.power)
  return new TypedThing<'power'>(consume(service.client, 'power', td))
}

/** A component mounted with the fake service's client. */
export interface Mounted {
  readonly root: HTMLElement
  /** The first element matching `selector`, in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** The elements matching `selector`, in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  /** Takes it out of the page, and stops the connection. */
  unmount(): void
}

/** `component`, mounted in an app with Pinia and `service`'s client provided. */
export function mountPower(service: PowerThings, component: Component): Mounted {
  const root = document.createElement('div')
  document.body.append(root)
  const app = createApp(defineComponent(() => () => h(component)))
  const pinia = createPinia()
  app.use(pinia)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    find<E extends Element = HTMLElement>(selector: string): E {
      const found = all<E>(selector)[0]
      if (found === undefined) throw new Error(`nothing matches \`${selector}\``)
      return found
    },
    all,
    unmount() {
      app.runWithContext(() => useConnectionStore().connection.stop())
      app.unmount()
      root.remove()
    },
  }
}
