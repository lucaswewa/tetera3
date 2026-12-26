// What the browser would fetch itself by a plain URL, fetched with the service's token instead
// (ADR-0033): a picture, shown from an object URL, let go once it isn't; a download, saved as the
// service or the link names it; and on loopback, where the service asks for no token, the plain
// URL as before.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, shallowRef } from 'vue'
import { Client, TIME_LIMIT } from './client'
import type { ApiError } from './errors'
import { SAVE_KEPT, filenameOf, saveFile, useDownloads, useImageSource } from './fetched'
import { BEARER, NO_SECURITY, ROOT, fakeServer, memoryStorage, never } from './testing'
import { TOKEN_KEY, Token } from './token'

/** The token the guarded service asks for. */
const SECRET = 's3cret'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
  document.body.innerHTML = ''
})

const tick = (ms = 0) => vi.advanceTimersByTimeAsync(ms)

const PICTURE = '/api/v1/gallery/one/thumbnail'
const OTHER = '/api/v1/gallery/two/thumbnail'

/**
 * A service that asks for `SECRET` if `guarded`, serving two pictures and a file; its client,
 * keeping `kept`, and told whether the service asks for a token as its descriptions would tell it.
 */
function service({ guarded = true, kept }: { guarded?: boolean; kept?: string } = {}) {
  const server = fakeServer({
    [`GET ${PICTURE}`]: () => new Response(new Blob(['one'], { type: 'image/jpeg' })),
    [`GET ${OTHER}`]: () => new Response(new Blob(['two'], { type: 'image/jpeg' })),
  })
  if (guarded) server.token = SECRET
  const token = new Token({
    storage: memoryStorage(kept === undefined ? {} : { [TOKEN_KEY]: kept }),
    events: null,
  })
  token.describe({ stage: { title: 'stage', ...(guarded ? BEARER : NO_SECURITY) } })
  const client = new Client({ root: ROOT, fetch: server.fetch, token })
  return { server, client, token }
}

/** Object URLs made and revoked, as the page's `URL` makes them. */
function objectUrls() {
  const made: Blob[] = []
  const revoked: string[] = []
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob: Blob | MediaSource) => {
    made.push(blob as Blob)
    return `blob:${ROOT}${made.length}`
  })
  vi.spyOn(URL, 'revokeObjectURL').mockImplementation((url: string) => void revoked.push(url))
  return { made, revoked }
}

describe('a picture', () => {
  it('is its plain URL on loopback, where the service asks for no token', async () => {
    const { client, server } = service({ guarded: false })
    const url = shallowRef<string | undefined>(PICTURE)
    const scope = effectScope()
    const source = scope.run(() => useImageSource(url, { client }))!
    expect(source.value).toBe(new URL(PICTURE, ROOT).href)
    url.value = undefined
    await nextTick()
    expect(source.value).toBeUndefined()
    expect(server.received).toHaveLength(0)
    scope.stop()
  })

  it('is fetched with the token, and shown from an object URL', async () => {
    const urls = objectUrls()
    const { client, server } = service({ kept: SECRET })
    const scope = effectScope()
    const source = scope.run(() => useImageSource(PICTURE, { client }))!
    expect(source.value).toBeUndefined()
    await tick()
    expect(source.value).toBe(`blob:${ROOT}1`)
    expect(await urls.made[0]?.text()).toBe('one')
    expect(server.received[0]?.headers.get('Authorization')).toBe(`Bearer ${SECRET}`)
    scope.stop()
    expect(urls.revoked).toEqual([`blob:${ROOT}1`])
  })

  it('keeps the one shown until the next is fetched, then lets it go', async () => {
    const urls = objectUrls()
    const { client, server } = service({ kept: SECRET })
    let release = () => {}
    server.routes.set(
      'GET /api/v1/slow',
      () =>
        new Promise<Response>(
          (resolve) => (release = () => resolve(new Response(new Blob(['3'])))),
        ),
    )
    const url = shallowRef(PICTURE)
    const scope = effectScope()
    const source = scope.run(() => useImageSource(url, { client }))!
    await tick()
    url.value = OTHER
    await tick()
    expect([source.value, urls.revoked]).toEqual([`blob:${ROOT}2`, [`blob:${ROOT}1`]])
    url.value = '/api/v1/slow'
    await tick()
    expect([source.value, urls.revoked]).toEqual([`blob:${ROOT}2`, [`blob:${ROOT}1`]])
    release()
    await tick()
    expect(source.value).toBe(`blob:${ROOT}3`)
    expect(urls.revoked).toEqual([`blob:${ROOT}1`, `blob:${ROOT}2`])
    scope.stop()
    expect(urls.revoked).toEqual([`blob:${ROOT}1`, `blob:${ROOT}2`, `blob:${ROOT}3`])
  })

  it('gives up the one still fetched as another is asked for, or the component goes', async () => {
    const urls = objectUrls()
    const { client, server } = service({ kept: SECRET })
    server.routes.set('GET /api/v1/slow', () => never())
    const url = shallowRef<string | undefined>('/api/v1/slow')
    const scope = effectScope()
    const source = scope.run(() => useImageSource(url, { client }))!
    await tick()
    const first = server.received.at(-1)
    url.value = PICTURE
    await tick()
    expect([first?.signal?.aborted, source.value]).toEqual([true, `blob:${ROOT}1`])
    url.value = '/api/v1/slow'
    await tick()
    const second = server.received.at(-1)
    scope.stop()
    expect(second?.signal?.aborted).toBe(true)
    expect([source.value, urls.made.length, urls.revoked]).toEqual([
      undefined,
      1,
      [`blob:${ROOT}1`],
    ])
  })

  it('waits for the token, and is shown once it is given', async () => {
    objectUrls()
    const { client, token } = service()
    const scope = effectScope()
    const source = scope.run(() => useImageSource(PICTURE, { client }))!
    await tick()
    expect([source.value, token.asked.value]).toEqual([undefined, 'missing'])
    token.give(SECRET)
    await tick()
    expect(source.value).toBe(`blob:${ROOT}1`)
    scope.stop()
  })

  it('that can’t be fetched is told, as an image’s error is', async () => {
    objectUrls()
    const { client } = service({ kept: SECRET })
    const failed: ApiError[] = []
    const scope = effectScope()
    const source = scope.run(() =>
      useImageSource('/api/v1/missing', { client, failed: (e) => failed.push(e) }),
    )!
    await tick()
    expect(source.value).toBeUndefined()
    expect(failed.map((e) => e.status)).toEqual([404])
    scope.stop()
  })

  it('shows none once one can’t be fetched, and lets go of the one it showed', async () => {
    const urls = objectUrls()
    const { client } = service({ kept: SECRET })
    const url = shallowRef(PICTURE)
    const failed: ApiError[] = []
    const scope = effectScope()
    const source = scope.run(() => useImageSource(url, { client, failed: (e) => failed.push(e) }))!
    await tick()
    url.value = '/api/v1/missing'
    await tick()
    expect([source.value, urls.revoked, failed.length]).toEqual([undefined, [`blob:${ROOT}1`], 1])
    scope.stop()
  })

  it('is the plain URL again once the service asks for no token', async () => {
    const urls = objectUrls()
    const { client, token } = service({ kept: SECRET })
    const scope = effectScope()
    const source = scope.run(() => useImageSource(PICTURE, { client }))!
    await tick()
    token.describe({ stage: { title: 'stage', ...NO_SECURITY } })
    await tick()
    expect([source.value, urls.revoked]).toEqual([new URL(PICTURE, ROOT).href, [`blob:${ROOT}1`]])
    scope.stop()
  })
})

describe('a file’s name', () => {
  it('is the Content-Disposition’s: in UTF-8, or plain, quoted or not', () => {
    expect(filenameOf('attachment; filename="capture 1.zip"')).toBe('capture 1.zip')
    expect(filenameOf('attachment; filename=log.txt')).toBe('log.txt')
    expect(filenameOf(`attachment; filename="a.zip"; filename*=UTF-8''%C3%A9t%C3%A9.zip`)).toBe(
      'été.zip',
    )
    expect(filenameOf('attachment; filename="say \\"hi\\".txt"')).toBe('say "hi".txt')
    expect(filenameOf(`attachment; filename*=UTF-8''%E0%A4%A; filename="plain.zip"`)).toBe(
      'plain.zip',
    )
    expect(filenameOf('attachment')).toBeUndefined()
    expect(filenameOf(null)).toBeUndefined()
  })
})

describe('a download', () => {
  /** The links the page clicked to save a file: their object URL and name. */
  function saved() {
    const clicked: { href: string; download: string }[] = []
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
      this: HTMLAnchorElement,
    ) {
      clicked.push({ href: this.href, download: this.download })
    })
    return clicked
  }

  it('is saved as the service names it, fetched with the token, and let go after', async () => {
    const urls = objectUrls()
    const clicked = saved()
    const { client, server } = service({ kept: SECRET })
    server.routes.set(
      'GET /api/v1/gallery/one/zip',
      () =>
        new Response(new Blob(['zip']), {
          headers: { 'Content-Disposition': 'attachment; filename="one.zip"' },
        }),
    )
    await saveFile(client, '/api/v1/gallery/one/zip')
    expect(clicked).toEqual([{ href: `blob:${ROOT}1`, download: 'one.zip' }])
    expect(server.received[0]?.headers.get('Authorization')).toBe(`Bearer ${SECRET}`)
    expect(document.querySelectorAll('a')).toHaveLength(0)
    await tick(SAVE_KEPT - 1)
    expect(urls.revoked).toEqual([])
    await tick(1)
    expect(urls.revoked).toEqual([`blob:${ROOT}1`])
  })

  it('takes however long it takes, as the browser’s own download does', async () => {
    objectUrls()
    const clicked = saved()
    const { client, server } = service({ kept: SECRET })
    server.routes.set(
      'GET /api/v1/slow',
      () =>
        new Promise<Response>((resolve) =>
          setTimeout(() => resolve(new Response('late')), TIME_LIMIT * 3),
        ),
    )
    const saving = saveFile(client, '/api/v1/slow')
    await tick(TIME_LIMIT * 3)
    await saving
    expect(clicked.map((c) => c.download)).toEqual(['slow'])
  })

  it('is named as the link names it, or by its URL’s last part', async () => {
    objectUrls()
    const clicked = saved()
    const { client, server } = service({ kept: SECRET })
    server.routes.set('GET /api/v1/files/caf%C3%A9.txt', () => new Response('decoded'))
    server.routes.set('GET /api/v1/files/100%.txt', () => new Response('as it is'))
    await saveFile(client, PICTURE, { name: 'kept.jpg' })
    await saveFile(client, OTHER)
    await saveFile(client, '/api/v1/files/caf%C3%A9.txt')
    await saveFile(client, '/api/v1/files/100%.txt')
    expect(clicked.map((c) => c.download)).toEqual([
      'kept.jpg',
      'thumbnail',
      'café.txt',
      '100%.txt',
    ])
  })

  it('is the browser’s own on loopback: the link is let be', () => {
    const { client } = service({ guarded: false })
    const scope = effectScope()
    const files = scope.run(() => useDownloads(client))!
    const click = new MouseEvent('click', { cancelable: true })
    files.save(click, PICTURE)
    expect(click.defaultPrevented).toBe(false)
    expect(files.saving.value).toBe(false)
    scope.stop()
  })

  it('is fetched with the token in the link’s place, saying it saves, and what failed', async () => {
    objectUrls()
    const clicked = saved()
    const { client } = service({ kept: SECRET })
    const scope = effectScope()
    const files = scope.run(() => useDownloads(client))!
    const click = new MouseEvent('click', { cancelable: true })
    files.save(click, PICTURE, 'one.jpg')
    expect([click.defaultPrevented, files.saving.value]).toEqual([true, true])
    await tick()
    expect([files.saving.value, clicked.length, files.failure.value]).toEqual([false, 1, undefined])
    files.save(new MouseEvent('click', { cancelable: true }), '/api/v1/missing')
    await tick()
    expect(files.failure.value?.status).toBe(404)
    scope.stop()
  })
})
