/**
 * The token a service on the lab's network asks every caller for (ADR-0033), as the client keeps
 * and gives it:
 *
 * - **Kept in the browser,** in its local storage as `tetera.token`, for the service's origin: given
 *   once, it lasts until the service refuses it, or the browser signs out. Another tab of the app
 *   sees it given, and forgotten, through the storage's own events.
 * - **Given on every call,** as `Authorization: Bearer <token>`, its streams' among them; and to a
 *   binary stream's WebSocket as its first message, `{"authorization": "Bearer <token>"}`, while the
 *   service asks for one, as a browser's WebSocket can't send a header.
 * - **Wanted** when the service's descriptions say so, their `security` naming a bearer scheme, or
 *   when it refuses a call with 401, or closes a socket with 1008.
 * - **Asked for** while it is wanted and none is kept, and once the one kept is refused: the
 *   sign-in's dialog shows the question and gives the token. Meanwhile each call refused waits for
 *   it, and is tried again with it.
 * - **Forgotten** as the browser signs out: what was opened with it, the streams and the sockets,
 *   is ended, to be opened again with the next token, and the token is asked for again.
 *
 * On a service that asks for no token, nothing of this is seen: no call is refused, and nothing is
 * asked.
 */
import { markRaw, readonly, shallowRef, type Ref } from 'vue'
import type { ThingDescription } from './td'

/** Where the browser keeps the token: its local storage's key, for the service's origin. */
export const TOKEN_KEY = 'tetera.token'

/** The code a WebSocket is closed with when the service refuses its token: a policy violation. */
export const POLICY_VIOLATION = 1008

/**
 * Why the token is asked for: none is kept though the service asks for one; the one kept was
 * refused; or the browser signed out.
 */
export type Asked = 'missing' | 'refused' | 'signed-out'

/** What the token needs of the browser's storage: the page's `localStorage`, or a test's. */
export type TokenStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>

/** How a token's keeper is made. Each part has a default for the page. */
export interface TokenOptions {
  /** Where the token is kept: the page's local storage, or none where the page has none. */
  storage?: TokenStorage | null | undefined
  /** Its key there. */
  key?: string | undefined
  /** What tells of the storage's changes in another tab: the page's window, where there is one. */
  events?: Pick<Window, 'addEventListener'> | null | undefined
}

/** The page's local storage, if it has one it can reach. */
function pageStorage(): TokenStorage | undefined {
  try {
    return typeof window === 'undefined' ? undefined : (window.localStorage ?? undefined)
  } catch {
    // A page whose storage is refused it keeps the token for this visit alone.
    return undefined
  }
}

/** `text` as a token: its spaces and line ends taken off, as an administrator may copy them. */
export function tokenOf(text: string): string {
  return text.trim()
}

/** Whether `td`'s `security` names a scheme of its `securityDefinitions` that is a bearer token. */
export function asksForToken(td: ThingDescription): boolean {
  const names: readonly unknown[] = [td.security ?? []].flat()
  const definitions: unknown = td.securityDefinitions
  if (typeof definitions !== 'object' || definitions === null) return false
  return names.some((name) => {
    if (typeof name !== 'string') return false
    const scheme: unknown = (definitions as Record<string, unknown>)[name]
    return (
      typeof scheme === 'object' &&
      scheme !== null &&
      String((scheme as { scheme?: unknown }).scheme).toLowerCase() === 'bearer'
    )
  })
}

/** The token of one service, kept for the browser. */
export class Token {
  readonly #storage: TokenStorage | undefined
  readonly #key: string
  #value: string | undefined
  readonly #kept = shallowRef(false)
  readonly #wanted = shallowRef(false)
  readonly #asked = shallowRef<Asked | undefined>(undefined)
  /** Whether a token is kept: never what it is, which nothing shows. */
  readonly kept: Readonly<Ref<boolean>> = readonly(this.#kept)
  /** Whether the service asks every caller for the token, as it last said. */
  readonly wanted: Readonly<Ref<boolean>> = readonly(this.#wanted)
  /** Why the token is asked for now: none while it isn't. */
  readonly asked: Readonly<Ref<Asked | undefined>> = readonly(this.#asked)
  /** What waits for the next token: each call refused, and each socket that needs one. */
  readonly #waiting = new Set<() => void>()
  /** What is told as the browser signs out: what was opened with the token, to be ended. */
  readonly #forgetting = new Set<() => void>()

  constructor(options: TokenOptions = {}) {
    this.#storage = options.storage === null ? undefined : (options.storage ?? pageStorage())
    this.#key = options.key ?? TOKEN_KEY
    this.#value = this.#read()
    this.#kept.value = this.#value !== undefined
    const events =
      options.events === null
        ? undefined
        : (options.events ?? (typeof window === 'undefined' ? undefined : window))
    // Given, or forgotten, in another tab.
    events?.addEventListener('storage', (event) => {
      if (event.key === null || event.key === this.#key) this.#changedElsewhere()
    })
    // Never made reactive: a proxy can't reach its private fields.
    markRaw(this)
  }

  /** The token kept, to send: never to show. */
  get current(): string | undefined {
    return this.#value
  }

  /** The `Authorization` header that gives `token`, the one kept unless told. */
  header(token: string | undefined = this.#value): string | undefined {
    return token === undefined ? undefined : `Bearer ${token}`
  }

  /**
   * A socket's first message, which gives it `token`, the one kept unless told: only while the
   * service asks for one, as one that doesn't would read it as the stream's parameters.
   */
  firstMessage(token: string | undefined = this.#value): string | undefined {
    if (!this.#wanted.value || token === undefined) return undefined
    return JSON.stringify({ authorization: this.header(token) })
  }

  /**
   * Reads what the service's descriptions say of the token: wanted if any names a bearer scheme,
   * and asked for then if none is kept. Descriptions that ask for none let what waits try again
   * without it. No descriptions say nothing.
   */
  describe(descriptions: Readonly<Record<string, ThingDescription>>): void {
    if (typeof descriptions !== 'object' || descriptions === null) return
    const all = Object.values(descriptions)
    if (all.length === 0) return
    const wanted = all.some(asksForToken)
    this.#wanted.value = wanted
    if (wanted) {
      if (this.#value === undefined) this.#asked.value ??= 'missing'
    } else if (this.#asked.value !== undefined) {
      this.#asked.value = undefined
      this.#wake()
    }
  }

  /**
   * A call, or a socket, that gave `sent` was refused: the service wants a token. If another is
   * kept by now, it is to be tried at once; else the one sent is forgotten, the token is asked
   * for, and this waits for the next. Rejects with `signal`'s reason if it aborts first.
   */
  refused(sent: string | undefined, signal?: AbortSignal): Promise<void> {
    this.#wanted.value = true
    // Given in another tab meanwhile, and not yet heard of.
    this.#adopt()
    const kept = this.#value
    if (kept !== undefined && kept !== sent) return Promise.resolve()
    if (kept !== undefined) {
      this.#drop()
      this.#asked.value = 'refused'
    } else {
      this.#asked.value ??= 'missing'
    }
    return this.#next(signal)
  }

  /** Whether a socket may open now: a token is kept, or the service asks for none. */
  get ready(): boolean {
    return this.#value !== undefined || !this.#wanted.value
  }

  /**
   * Waits until a socket may open: at once if it may now, else once a token is given. Rejects
   * with `signal`'s reason if it aborts first.
   */
  needed(signal?: AbortSignal): Promise<void> {
    if (this.ready) return Promise.resolve()
    this.#asked.value ??= 'missing'
    return this.#next(signal)
  }

  /** How many calls and sockets wait for the token. */
  get waiting(): number {
    return this.#waiting.size
  }

  /**
   * Keeps `token`, which the service took: it is no longer asked for, and what waits for it is
   * tried again with it.
   */
  give(token: string): void {
    const value = tokenOf(token)
    if (value === '') throw new Error('a token is never empty')
    try {
      this.#storage?.setItem(this.#key, value)
    } catch {
      // A browser that keeps nothing still has the token for this visit.
    }
    this.#take(value)
  }

  /**
   * Signs the browser out: the token is forgotten here and in its storage, what was opened with it
   * is ended, and it is asked for again if the service wants one.
   */
  forget(): void {
    try {
      this.#storage?.removeItem(this.#key)
    } catch {
      // Nothing was kept.
    }
    this.#signedOut()
  }

  /** Tells `listener` as the browser signs out, here or in another tab; the answer stops. */
  onForget(listener: () => void): () => void {
    this.#forgetting.add(listener)
    return () => this.#forgetting.delete(listener)
  }

  /** The token in the storage, if one is kept there. */
  #read(): string | undefined {
    try {
      const kept = this.#storage?.getItem(this.#key)
      const value = kept === null || kept === undefined ? '' : tokenOf(kept)
      return value === '' ? undefined : value
    } catch {
      return undefined
    }
  }

  /** Takes a token kept in the storage that this tab hasn't heard of yet. */
  #adopt(): void {
    const stored = this.#read()
    if (stored !== undefined && stored !== this.#value) this.#take(stored)
  }

  /** Keeps `value`: it is no longer asked for, and what waits for it goes on. */
  #take(value: string): void {
    this.#value = value
    this.#kept.value = true
    this.#asked.value = undefined
    this.#wake()
  }

  /** The token refused: forgotten, here and in the storage, unless another tab kept another. */
  #drop(): void {
    const refused = this.#value
    this.#value = undefined
    this.#kept.value = false
    try {
      if (this.#storage?.getItem(this.#key) === refused) this.#storage?.removeItem(this.#key)
    } catch {
      // Nothing to remove.
    }
  }

  /** Forgotten: what was opened with the token is ended, and it is asked for if wanted. */
  #signedOut(): void {
    if (this.#value === undefined) return
    this.#value = undefined
    this.#kept.value = false
    if (this.#wanted.value) this.#asked.value = 'signed-out'
    for (const listener of [...this.#forgetting]) listener()
  }

  /**
   * The storage changed in another tab: a token given there is taken, and one forgotten there is
   * forgotten here, as the browser signed out.
   */
  #changedElsewhere(): void {
    const stored = this.#read()
    if (stored === this.#value) return
    if (stored === undefined) this.#signedOut()
    else this.#take(stored)
  }

  /** Waits for the next token, or for the service to ask for none. */
  #next(signal: AbortSignal | undefined): Promise<void> {
    return new Promise((resolve, reject) => {
      if (signal?.aborted === true) return reject(signal.reason)
      const end = () => {
        this.#waiting.delete(woken)
        signal?.removeEventListener('abort', abort)
      }
      const woken = () => {
        end()
        resolve()
      }
      const abort = () => {
        end()
        reject(signal?.reason)
      }
      this.#waiting.add(woken)
      signal?.addEventListener('abort', abort, { once: true })
    })
  }

  /** Lets everything that waits for the token go on. */
  #wake(): void {
    for (const woken of [...this.#waiting]) woken()
  }
}
