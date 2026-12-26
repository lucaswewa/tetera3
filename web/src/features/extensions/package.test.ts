// A package uploaded (P2.17): its bytes POSTed as they are, as bytes of no type, to where the
// `extensions` Thing's `upload` says, resolved as the client resolves forms, through the client
// as a call's body, with no time limit; what was installed read back; every way it fails thrown
// as the client's own error, with the server's words and the guard that refused it; the limit
// checked by the caller before a byte goes; and on the lab's network, the service's token given,
// and waited for (P2.22, ADR-0033).
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ApiError, Client, TIME_LIMIT, TOKEN_KEY, Token } from '../../api'
import { ROOT, fakeServer, json, memoryStorage, problem } from '../../api/testing'
import { guardOf, isUploaded, packagesUrl, sizeSaid, tooLarge, uploadPackage } from './package'

afterEach(() => vi.unstubAllGlobals())

const client = new Client({ root: ROOT })
const UPLOAD = { href: '/api/v1/extensions/packages', limit: 2 * 1024 ** 3 }
const INSTALLED = { id: 'org.example.numbers', version: '0.1.0', sha256: 'ab', changed: true }

const tetx = () => new File([new Uint8Array([0x50, 0x4b, 0x03, 0x04])], 'numbers.tetx')

/** The page's fetch, answering `answer`, and what it was asked. */
function pageFetch(answer: () => Response | Promise<Response>) {
  const asked: { url: string; init: RequestInit }[] = []
  vi.stubGlobal('fetch', async (url: URL | string, init: RequestInit) => {
    asked.push({ url: String(url), init })
    return answer()
  })
  return asked
}

describe('a package uploaded', () => {
  it('goes where the upload says, resolved as the client resolves forms', () => {
    const url = packagesUrl(client, UPLOAD)
    expect(url.href).toBe('http://tetera.test/api/v1/extensions/packages')
  })

  it('POSTs the file’s bytes as they are, as bytes, and gives what was installed', async () => {
    const asked = pageFetch(() => json(INSTALLED))
    const file = tetx()
    expect(await uploadPackage(client, UPLOAD, file)).toEqual(INSTALLED)
    expect(asked).toHaveLength(1)
    expect(asked[0]?.url).toBe('http://tetera.test/api/v1/extensions/packages')
    expect(asked[0]?.init.method).toBe('POST')
    expect(asked[0]?.init.body).toBe(file)
    // A package is bytes, whatever type its file says.
    expect(new Headers(asked[0]?.init.headers).get('Content-Type')).toBe('application/octet-stream')
    const zipped = new File([new Uint8Array([1])], 'numbers.tetx', { type: 'application/zip' })
    await uploadPackage(client, UPLOAD, zipped)
    expect(new Headers(asked[1]?.init.headers).get('Content-Type')).toBe('application/octet-stream')
  })

  it('takes however long the package takes, as a large one does over a slow network', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      // As the page's fetch does, it gives up when its signal aborts.
      vi.stubGlobal(
        'fetch',
        (_url: URL | string, init: RequestInit) =>
          new Promise<Response>((resolve, reject) => {
            init.signal?.addEventListener('abort', () => reject(init.signal?.reason))
            setTimeout(() => resolve(json(INSTALLED)), TIME_LIMIT * 4)
          }),
      )
      const sent = uploadPackage(client, UPLOAD, tetx())
      await vi.advanceTimersByTimeAsync(TIME_LIMIT * 4)
      expect(await sent).toEqual(INSTALLED)
    } finally {
      vi.useRealTimers()
    }
  })

  it('is refused in the server’s words, naming the guard that refused it', async () => {
    pageFetch(
      () =>
        new Response(
          JSON.stringify({
            type: 'https://tetera.dev/problems#invalid_argument',
            title: 'Invalid argument',
            status: 422,
            detail: 'the package is refused by its manifest guard: it has no `manifest.toml`',
            instance: null,
            guard: 'manifest',
          }),
          { status: 422, headers: { 'Content-Type': 'application/problem+json' } },
        ),
    )
    const error = await uploadPackage(client, UPLOAD, tetx()).catch((e: unknown) => e)
    expect(error).toBeInstanceOf(ApiError)
    expect(error).toMatchObject({
      kind: 'invalid',
      status: 422,
      reason: 'invalid_argument',
      message: 'the package is refused by its manifest guard: it has no `manifest.toml`',
    })
    expect(guardOf(error)).toBe('manifest')
  })

  it('is busy while a version’s folder is kept until the next start, with no guard', async () => {
    pageFetch(() =>
      problem(
        409,
        'Busy',
        'busy: org.example.numbers 0.1.0 was removed and is kept until the next start',
        'https://tetera.dev/problems#busy',
      ),
    )
    const error = await uploadPackage(client, UPLOAD, tetx()).catch((e: unknown) => e)
    expect(error).toMatchObject({ kind: 'busy', status: 409 })
    expect(guardOf(error)).toBeUndefined()
    expect(guardOf(new Error('no'))).toBeUndefined()
    expect(guardOf(new ApiError('invalid', 'no', { body: { guard: '' } }))).toBeUndefined()
  })

  it('throws the client’s error for an answer that isn’t what was installed, or none', async () => {
    pageFetch(() => new Response('not json', { status: 200 }))
    await expect(uploadPackage(client, UPLOAD, tetx())).rejects.toMatchObject({
      kind: 'server',
      message: 'the answer from /api/v1/extensions/packages isn’t JSON',
    })
    pageFetch(() => json({ id: 'org.example.numbers' }))
    await expect(uploadPackage(client, UPLOAD, tetx())).rejects.toMatchObject({
      kind: 'server',
      message: 'the answer from /api/v1/extensions/packages isn’t what was installed',
    })
    vi.stubGlobal('fetch', () => Promise.reject(new TypeError('Failed to fetch')))
    await expect(uploadPackage(client, UPLOAD, tetx())).rejects.toMatchObject({ kind: 'network' })
  })

  it('is given up when its signal aborts', async () => {
    vi.stubGlobal(
      'fetch',
      (_url: URL | string, init: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init.signal?.addEventListener('abort', () => reject(init.signal?.reason))
        }),
    )
    const stop = new AbortController()
    const sent = uploadPackage(client, UPLOAD, tetx(), { signal: stop.signal })
    stop.abort()
    await expect(sent).rejects.toMatchObject({ kind: 'aborted' })
  })

  it('gives the token on the lab’s network, and waits for it, as every call does', async () => {
    const server = fakeServer({ 'POST /api/v1/extensions/packages': () => json(INSTALLED) })
    server.token = 's3cret'
    const storage = memoryStorage({ [TOKEN_KEY]: 'last year’s' })
    const token = new Token({ storage, events: null })
    const guarded = new Client({ root: ROOT, fetch: server.fetch, token })
    const file = tetx()
    const sent = uploadPackage(guarded, UPLOAD, file)
    await vi.waitFor(() => expect(token.asked.value).toBe('refused'))
    token.give('s3cret')
    expect(await sent).toEqual(INSTALLED)
    expect(server.received.map((r) => r.headers.get('Authorization'))).toEqual([
      'Bearer last year’s',
      'Bearer s3cret',
    ])
    // The same bytes, sent again as they were.
    expect(server.received.map((r) => r.bytes)).toEqual([file, file])
  })
})

describe('what was installed', () => {
  it('is an ID, a version, a SHA-256 and whether it changed anything', () => {
    expect(isUploaded(INSTALLED)).toBe(true)
    expect(isUploaded({ ...INSTALLED, changed: 'yes' })).toBe(false)
    expect(isUploaded(null)).toBe(false)
    expect(isUploaded('installed')).toBe(false)
  })
})

describe('the limit', () => {
  it('refuses a package of more bytes than the upload takes, before it is sent', () => {
    const upload = { href: UPLOAD.href, limit: 4 }
    expect(tooLarge(new Blob([new Uint8Array(4)]), upload)).toBe(false)
    expect(tooLarge(new Blob([new Uint8Array(5)]), upload)).toBe(true)
  })

  it('is said in binary units', () => {
    expect(sizeSaid(0)).toBe('0 bytes')
    expect(sizeSaid(1)).toBe('1 byte')
    expect(sizeSaid(131)).toBe('131 bytes')
    expect(sizeSaid(1024)).toBe('1 KiB')
    expect(sizeSaid(1_344_758)).toBe('1.3 MiB')
    expect(sizeSaid(2 * 1024 ** 3)).toBe('2 GiB')
    expect(sizeSaid(15.5 * 1024 ** 2)).toBe('16 MiB')
    expect(sizeSaid(3 * 1024 ** 5)).toBe('3072 TiB')
  })
})
