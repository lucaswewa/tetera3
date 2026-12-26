/**
 * What the browser would fetch itself, by a plain URL, fetched with the service's token instead
 * (ADR-0033): an `<img>`'s picture, and a link's download. The browser gives such a request no
 * header, and a service on the lab's network takes the token only from one, so it would refuse
 * each with 401; nor can a service worker add one over plain HTTP beyond loopback.
 *
 * - **A picture** is fetched with the token, and shown from an object URL, let go once it is no
 *   longer shown.
 * - **A download** is fetched with the token and held whole in the browser, as a blob, then saved
 *   as the service names it, or as the link does. A file too large to hold would need a download
 *   ticket, which ADR-0033 doesn't have.
 *
 * On a service that asks for no token, as on loopback, each is the plain URL as before: the
 * browser fetches it itself, and nothing changes.
 */
import {
  onScopeDispose,
  readonly,
  shallowRef,
  toValue,
  watch,
  type MaybeRefOrGetter,
  type Ref,
} from 'vue'
import type { Client } from './client'
import { ApiError, unanswered } from './errors'
import { useClient } from './store'

/** `url` as a string, resolved against `client`'s root if it is a path. */
function hrefOf(client: Client, url: URL | string): string {
  return new URL(url, client.root).href
}

/**
 * The `src` of the picture at `url`, for an `<img>`: the URL itself on a service that asks for no
 * token; else its bytes, fetched with the token, as an object URL. As an `<img>` keeps the picture
 * it shows until the next has loaded, the one shown stays until the next is fetched, so frames
 * played don't flicker; each is revoked once another is shown, or the component goes. Undefined
 * for no `url`, until the first is fetched, and once one can't be: that is told to `failed`, as an
 * `<img>` tells its `error`.
 */
export function useImageSource(
  url: MaybeRefOrGetter<URL | string | undefined>,
  { client = useClient(), failed }: { client?: Client; failed?: (error: ApiError) => void } = {},
): Readonly<Ref<string | undefined>> {
  const source = shallowRef<string | undefined>(undefined)
  /** The object URL shown, if one is. */
  let held: string | undefined
  let fetching: AbortController | undefined

  /** `src` shown, an object URL to revoke later if `own`, and the one shown before let go. */
  function show(src: string | undefined, own = false) {
    const before = held
    held = own ? src : undefined
    source.value = src
    if (before !== undefined) URL.revokeObjectURL(before)
  }

  watch(
    [() => toValue(url), client.token.wanted],
    async ([at, wanted]) => {
      fetching?.abort()
      fetching = undefined
      if (at === undefined || !wanted) {
        show(at === undefined ? undefined : hrefOf(client, at))
        return
      }
      const mine = (fetching = new AbortController())
      try {
        const blob = await client.download(new URL(hrefOf(client, at)), { signal: mine.signal })
        if (!mine.signal.aborted) show(URL.createObjectURL(blob), true)
      } catch (e) {
        if (mine.signal.aborted) return
        show(undefined)
        failed?.(e instanceof ApiError ? e : unanswered('network', e))
      } finally {
        if (fetching === mine) fetching = undefined
      }
    },
    { immediate: true },
  )
  onScopeDispose(() => {
    fetching?.abort()
    show(undefined)
  })
  return readonly(source)
}

/**
 * The name `header`, a `Content-Disposition`, gives a file: RFC 6266's `filename*`, in UTF-8, or
 * its `filename`. Undefined if it gives none.
 */
export function filenameOf(header: string | null | undefined): string | undefined {
  if (header === null || header === undefined) return undefined
  const extended = /\bfilename\*\s*=\s*[^']*'[^']*'([^;]+)/i.exec(header)?.[1]
  if (extended !== undefined) {
    try {
      return decodeURIComponent(extended.trim())
    } catch {
      // Not percent-encoded as it should be: the plain name, if there is one.
    }
  }
  const plain = /\bfilename\s*=\s*("(?:[^"\\]|\\.)*"|[^;]*)/i.exec(header)?.[1]?.trim()
  if (plain === undefined || plain === '') return undefined
  return plain.startsWith('"') ? plain.slice(1, -1).replace(/\\(.)/g, '$1') : plain
}

/** The last part of `href`'s path, decoded if it can be, as the browser names a file by it. */
function lastPart(href: string): string {
  const last = new URL(href).pathname.split('/').at(-1) ?? ''
  try {
    return decodeURIComponent(last)
  } catch {
    return last
  }
}

/** How long a saved download's object URL is kept, ms: the browser has started the save by then. */
export const SAVE_KEPT = 60_000

/**
 * Saves the file at `url` as a link's `download` does, fetched with the token, however long it
 * takes: named `name`, or as the service names it, or by the URL's last part. It throws an
 * `ApiError` as a call does; the caller's `signal` gives up.
 */
export async function saveFile(
  client: Client,
  url: URL | string,
  { name, signal }: { name?: string | undefined; signal?: AbortSignal | undefined } = {},
): Promise<void> {
  const href = hrefOf(client, url)
  const { blob, named } = await client.call(
    new URL(href),
    { accept: '*/*', timeLimit: Infinity, signal },
    async (response) => ({
      blob: await response.blob(),
      named: filenameOf(response.headers.get('Content-Disposition')),
    }),
  )
  const link = document.createElement('a')
  link.href = URL.createObjectURL(blob)
  link.download = name ?? named ?? lastPart(href)
  link.hidden = true
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(link.href), SAVE_KEPT)
}

/**
 * A link's download, fetched with the token where the service asks for one: `save` is the link's
 * `click`, which lets the browser fetch the file itself on a service that asks for none, and
 * else saves it through the client, saying meanwhile that it is saving, and what failed.
 */
export function useDownloads(client: Client = useClient()) {
  const saving = shallowRef(false)
  const failure = shallowRef<ApiError | undefined>(undefined)
  const pending = new Set<AbortController>()
  onScopeDispose(() => pending.forEach((controller) => controller.abort()))

  /** The link to `url` clicked, its file named `name` if the link names it. */
  function save(event: MouseEvent, url: URL | string, name?: string): void {
    if (!client.token.wanted.value) return
    event.preventDefault()
    const controller = new AbortController()
    pending.add(controller)
    saving.value = true
    failure.value = undefined
    saveFile(client, url, { name, signal: controller.signal })
      .catch((e: unknown) => {
        if (controller.signal.aborted) return
        failure.value = e instanceof ApiError ? e : unanswered('network', e)
      })
      .finally(() => {
        pending.delete(controller)
        saving.value = pending.size > 0
      })
  }

  return {
    save,
    /** Whether a file is being fetched to save. */
    saving: readonly(saving),
    /** What failed of the last file saved, until the next. */
    failure: readonly(failure),
  }
}
