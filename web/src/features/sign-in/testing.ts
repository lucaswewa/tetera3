// The sign-in in a unit test (P2.22): a fake service on the lab's network, which asks for its
// token, `SECRET`, and serves teta-wot's list of invocations, where the client checks a token, and
// one property; its client, keeping its token in a storage of the test's own, which another tab
// changes; and the sign-in mounted with the client, as the app provides it.
import { createApp, type Component } from 'vue'
import { Client, TOKEN_CHECK, TOKEN_KEY, Token, provideClient } from '../../api'
import { ROOT, describeThing, fakeServer, json, memoryStorage } from '../../api/testing'
import SignIn from './SignIn.vue'

/** The token the fake service asks for. */
export const SECRET = 'c0ffee5ecret'

/** What the fake service's one property reads. */
export const STEP = '/api/v1/stage/step'

/** The fake service, its client, and the browser's storage of the token. */
export class SignInService {
  readonly server = fakeServer({
    [`GET /api/v1/${TOKEN_CHECK}`]: () => json([]),
    [`GET ${STEP}`]: () => json(5),
  })
  readonly storage: ReturnType<typeof memoryStorage>
  readonly client: Client
  readonly #tabs: ((event: StorageEvent) => void)[] = []

  /**
   * The service asks for `token`, or for none if it is null, as on loopback; the browser keeps
   * `kept` from before.
   */
  constructor({ token = SECRET, kept }: { token?: string | null; kept?: string } = {}) {
    this.server.token = token ?? undefined
    const security = token === null ? 'none' : 'token'
    const descriptions = { stage: describeThing('stage', {}, { security }) }
    this.server.routes.set('GET /api/v1/thing_descriptions/', () => json(descriptions))
    this.storage = memoryStorage(kept === undefined ? {} : { [TOKEN_KEY]: kept })
    const events = {
      addEventListener: (type: string, listener: (event: StorageEvent) => void) => {
        if (type === 'storage') this.#tabs.push(listener)
      },
    } as Pick<Window, 'addEventListener'>
    const keeper = new Token({ storage: this.storage, events })
    this.client = new Client({ root: ROOT, fetch: this.server.fetch, token: keeper })
  }

  /** The service's descriptions read, as the connection reads them first. */
  async described(): Promise<void> {
    await this.client.descriptions()
  }

  /** Another tab of the app keeps `token` in the browser, or forgets the one kept. */
  otherTab(token: string | undefined): void {
    if (token === undefined) this.storage.kept.delete(TOKEN_KEY)
    else this.storage.kept.set(TOKEN_KEY, token)
    for (const listener of this.#tabs) listener({ key: TOKEN_KEY } as StorageEvent)
  }

  /** How many tokens the sign-in gave the service to check. */
  get checks(): number {
    return this.server.received.filter((r) => r.url.pathname.endsWith(TOKEN_CHECK)).length
  }
}

/** The sign-in, or `component`, mounted with `service`'s client. */
export interface MountedSignIn {
  readonly root: HTMLElement
  /** The first element matching `selector` in the document; throws if none. */
  find<E extends Element = HTMLElement>(selector: string): E
  /** Every element matching `selector` in the document. */
  all<E extends Element = HTMLElement>(selector: string): E[]
  unmount(): void
}

export function mountSignIn(service: SignInService, component: Component = SignIn): MountedSignIn {
  const root = document.createElement('div')
  document.body.append(root)
  const app = createApp(component)
  provideClient(app, service.client)
  app.mount(root)
  const all = <E extends Element = HTMLElement>(selector: string): E[] => [
    ...document.body.querySelectorAll<E>(selector),
  ]
  return {
    root,
    all,
    find<E extends Element = HTMLElement>(selector: string): E {
      const found = all<E>(selector)[0]
      if (found === undefined) throw new Error(`nothing matches \`${selector}\``)
      return found
    },
    unmount() {
      app.unmount()
      root.remove()
    },
  }
}
