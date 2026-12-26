// A picture laid on the simulated slide: found at the description's `edit-media` link, its bytes
// PUT as they are with its name in the query, as a call's body through the client; what the slide
// shows read back; every way it fails thrown as the client's own error, with the service's words;
// and on the lab's network, the service's token given, and waited for (P2.22, ADR-0033).
import { afterEach, describe, expect, it, vi } from 'vitest'
import { ApiError, Client, TIME_LIMIT, TOKEN_KEY, Token } from '../../api'
import { ROOT, fakeServer, json, memoryStorage, problem } from '../../api/testing'
import type { ThingDescription } from '../../api/td'
import { pictureSaid, uploadHref, uploadPicture, uploadUrl, type PictureFile } from './upload'

afterEach(() => vi.unstubAllGlobals())

const client = new Client({ root: ROOT })

/** The simulation's description, with `links`. */
const described = (links: ThingDescription['links']): ThingDescription => ({
  title: 'simulation',
  links,
})

const slide = (name = 'slide 1.png'): PictureFile =>
  new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], name, { type: 'image/png' })

/** The page's fetch, answering `answer`, and what it was asked. */
function pageFetch(answer: () => Response | Promise<Response>) {
  const asked: { url: string; init: RequestInit }[] = []
  vi.stubGlobal('fetch', async (url: URL | string, init: RequestInit) => {
    asked.push({ url: String(url), init })
    return answer()
  })
  return asked
}

describe('the upload', () => {
  it('is the description’s edit-media link to sample_image, and nothing else', () => {
    const upload = { href: '/api/v1/simulation/sample_image', rel: 'edit-media' }
    const stream = { href: '/api/v1/simulation/sample_image', rel: 'alternate' }
    expect(uploadHref(described([stream, upload]))).toBe('/api/v1/simulation/sample_image')
    expect(uploadHref(described([stream]))).toBeUndefined()
    expect(uploadHref(described([{ href: '/api/v1/simulation/other', rel: 'edit-media' }]))).toBe(
      undefined,
    )
    expect(uploadHref(undefined)).toBeUndefined()
  })

  it('names the picture in the query, resolved as the client resolves forms', () => {
    const url = uploadUrl(client, '/api/v1/simulation/sample_image', 'slide 1 & 2.png')
    expect(url.origin + url.pathname).toBe('http://tetera.test/api/v1/simulation/sample_image')
    expect(url.searchParams.get('name')).toBe('slide 1 & 2.png')
  })

  it('PUTs the file’s bytes as they are, and gives what the slide shows', async () => {
    const asked = pageFetch(() =>
      json({ name: 'slide 1.png', width: 64, height: 48, uploaded: true }),
    )
    const file = slide()
    const laid = await uploadPicture(client, '/api/v1/simulation/sample_image', file)
    expect(laid).toEqual({ name: 'slide 1.png', width: 64, height: 48, uploaded: true })
    expect(asked).toHaveLength(1)
    expect(asked[0]?.url).toBe('http://tetera.test/api/v1/simulation/sample_image?name=slide+1.png')
    expect(asked[0]?.init.method).toBe('PUT')
    expect(asked[0]?.init.body).toBe(file)
    expect(new Headers(asked[0]?.init.headers).get('Content-Type')).toBe('image/png')
  })

  it('sends a file of no known type as bytes', async () => {
    const asked = pageFetch(() => json({ name: 'x', width: 1, height: 1, uploaded: true }))
    await uploadPicture(client, '/api/v1/simulation/sample_image', new File([], 'x'))
    expect(new Headers(asked[0]?.init.headers).get('Content-Type')).toBe('application/octet-stream')
  })

  it('takes however long the picture takes, as the browser’s own upload did', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      const said = { name: 'slide 1.png', width: 64, height: 48, uploaded: true }
      // As the page's fetch does, it gives up when its signal aborts.
      vi.stubGlobal(
        'fetch',
        (_url: URL | string, init: RequestInit) =>
          new Promise<Response>((resolve, reject) => {
            const sent = setTimeout(() => resolve(json(said)), TIME_LIMIT * 3)
            init.signal?.addEventListener('abort', () => {
              clearTimeout(sent)
              reject(init.signal?.reason)
            })
          }),
      )
      const laid = uploadPicture(client, '/api/v1/simulation/sample_image', slide())
      const settled = laid.catch((e: unknown) => e)
      await vi.advanceTimersByTimeAsync(TIME_LIMIT * 3)
      expect(await settled).toEqual(said)
    } finally {
      vi.useRealTimers()
    }
  })

  it('throws the service’s words for a file it refuses', async () => {
    pageFetch(() =>
      problem(
        422,
        'Unprocessable Entity',
        'the picture can’t be read: not a PNG, a JPEG or a TIFF',
        'https://tetera.dev/problems#invalid_argument',
      ),
    )
    const failed = uploadPicture(client, '/api/v1/simulation/sample_image', slide())
    await expect(failed).rejects.toBeInstanceOf(ApiError)
    await expect(failed).rejects.toMatchObject({
      kind: 'invalid',
      status: 422,
      message: 'the picture can’t be read: not a PNG, a JPEG or a TIFF',
    })
  })

  it('throws when there is no answer, or one it can’t read', async () => {
    vi.stubGlobal('fetch', async () => {
      throw new TypeError('Failed to fetch')
    })
    await expect(
      uploadPicture(client, '/api/v1/simulation/sample_image', slide()),
    ).rejects.toMatchObject({ kind: 'network' })
    pageFetch(() => json({ width: 'wide' }))
    await expect(
      uploadPicture(client, '/api/v1/simulation/sample_image', slide()),
    ).rejects.toMatchObject({ kind: 'server' })
    pageFetch(() => new Response('<html>', { status: 200 }))
    await expect(
      uploadPicture(client, '/api/v1/simulation/sample_image', slide()),
    ).rejects.toMatchObject({ kind: 'server' })
  })

  it('says it was given up when it is aborted', async () => {
    const controller = new AbortController()
    vi.stubGlobal('fetch', async () => {
      controller.abort()
      throw new DOMException('aborted', 'AbortError')
    })
    await expect(
      uploadPicture(client, '/api/v1/simulation/sample_image', slide(), {
        signal: controller.signal,
      }),
    ).rejects.toMatchObject({ kind: 'aborted' })
  })

  it('gives the token on the lab’s network, and waits for it, as every call does', async () => {
    const server = fakeServer({
      'PUT /api/v1/simulation/sample_image': () =>
        json({ name: 'slide 1.png', width: 64, height: 48, uploaded: true }),
    })
    server.token = 's3cret'
    const storage = memoryStorage({ [TOKEN_KEY]: 'last year’s' })
    const token = new Token({ storage, events: null })
    const guarded = new Client({ root: ROOT, fetch: server.fetch, token })
    const file = slide()
    const laid = uploadPicture(guarded, '/api/v1/simulation/sample_image', file)
    await vi.waitFor(() => expect(token.asked.value).toBe('refused'))
    token.give('s3cret')
    expect(await laid).toMatchObject({ name: 'slide 1.png', uploaded: true })
    expect(server.received.map((r) => r.headers.get('Authorization'))).toEqual([
      'Bearer last year’s',
      'Bearer s3cret',
    ])
    // The same bytes, sent again as they were.
    expect(server.received.map((r) => r.bytes)).toEqual([file, file])
  })

  it('says what the slide shows of a picture', () => {
    expect(pictureSaid({ name: 'slide.tif', width: 2048, height: 1536, uploaded: true })).toBe(
      'slide.tif, 2048 × 1536 pixels',
    )
    expect(pictureSaid({ name: null, width: 640, height: 480, uploaded: false })).toBe(
      'The picture the camera started with, 640 × 480 pixels',
    )
  })
})
