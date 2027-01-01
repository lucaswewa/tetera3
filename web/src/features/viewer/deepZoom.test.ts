// Deep zoom's wrapper (P4.09), after Tetera's test of its own, over OpenSeadragon by hand and a
// service by hand: a viewer without the library's buttons and keys; the descriptor and each tile
// fetched through the app's client, with the token where one is asked for, four tiles at once; the
// picture shown once its first view's tiles have come, its scale told as it moves, and its pixels
// drawn as squares from twice their size; every request let go as it closes, and said nowhere; a
// picture that can't be had said, with nothing left of it, and a tile that can't, said.
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { Client } from '../../api'
import { ROOT, problem } from '../../api/testing'
import { until } from '../../ui/testing'
import { AT_ONCE, LET_GO, openDeepZoom, turns, type Size } from './deepZoom'
import { dzi, fake, lastViewer } from './testing'

vi.mock('openseadragon', async () => (await import('./testing')).library())

/** Where the descriptor is, and its tiles. */
const AT = `${ROOT}captures/abc/artifacts/mosaic.dzi`
const TILES = '/api/v1/captures/abc/artifacts/mosaic_files/'
const SECRET = 's3cret'

/** A request the service by hand was asked. */
interface Asked {
  readonly path: string
  readonly headers: Headers
  readonly signal: AbortSignal | undefined
}

/** What the service by hand answers: a descriptor, and with `token`, nothing without it. */
interface Serving {
  readonly descriptor?: string | Response
  readonly token?: string
  readonly still?: boolean
}

/**
 * The service by hand: the descriptor `descriptor` says, unless it is refused, and of the tiles
 * those `holding` names answered only once let go, those `refusing` names refused, and the rest
 * answered at once; with `token`, nothing answered without it.
 */
function service({ descriptor = dzi(3000, 2000), token = '' }: Serving = {}) {
  const asked: Asked[] = []
  const holding = new Set<string>()
  const refusing = new Set<string>()
  /** Each held tile's answer, to give. */
  const answers = new Map<string, () => void>()
  const fetch: typeof globalThis.fetch = (input, init = {}) => {
    const path = new URL(String(input)).pathname
    const headers = new Headers(init.headers)
    const signal = init.signal ?? undefined
    asked.push({ path, headers, signal })
    if (token !== '' && headers.get('Authorization') !== `Bearer ${token}`) {
      return Promise.resolve(problem(401, 'Unauthorized', 'the token is needed'))
    }
    if (path.endsWith('.dzi')) {
      return Promise.resolve(
        typeof descriptor === 'string'
          ? new Response(descriptor, { headers: { 'Content-Type': 'application/xml' } })
          : descriptor,
      )
    }
    const jpeg = () => new Response(new Blob(['a JPEG'], { type: 'image/jpeg' }))
    if (refusing.has(path)) return Promise.resolve(problem(404, 'Not Found', 'no such tile'))
    if (!holding.has(path)) return Promise.resolve(jpeg())
    return new Promise((answer, fail) => {
      answers.set(path, () => answer(jpeg()))
      signal?.addEventListener('abort', () => fail(signal.reason), { once: true })
    })
  }
  const client = new Client({ root: ROOT, fetch })
  if (token !== '') client.token.give(token)
  return { client, asked, holding, refusing, answers }
}

/** The wrapper over the service by hand, and what it told. */
function opened({ still = false, ...serving }: Serving = {}) {
  const served = service(serving)
  const told = {
    views: [] as number[],
    shown: [] as (Size | undefined)[],
    failed: [] as string[],
    sharp: [] as boolean[],
  }
  const zoom = openDeepZoom(
    document.createElement('div'),
    served.client,
    new URL(AT),
    {
      view: (scale) => told.views.push(scale),
      shown: (size) => told.shown.push(size),
      failed: (why) => told.failed.push(why),
      sharp: (now) => told.sharp.push(now),
    },
    { still, step: 1.5, mostPixels: 8 },
  )
  const viewer = lastViewer()
  const tiles = () => served.asked.filter((one) => one.path.startsWith(TILES))
  return { ...served, told, zoom, viewer, tiles }
}

/** The wrapper, its picture added by the library once the descriptor is read. */
async function added(serving: Serving = {}) {
  const open = opened(serving)
  await until(() => expect(open.viewer.added).toHaveLength(1))
  return { ...open, item: open.viewer.add() }
}

beforeEach(() => {
  fake.viewers.length = 0
  fake.errors.length = 0
})

describe('deep zoom', () => {
  it('is a viewer without the library’s buttons and keys, with its navigator, still if asked', () => {
    const { viewer } = opened()
    expect(viewer.options).toMatchObject({
      drawer: 'canvas',
      tabIndex: -1,
      keyboardNavEnabled: false,
      showNavigationControl: false,
      showNavigator: true,
      navigatorAutoFade: false,
      navigatorOpacity: 1,
      animationTime: 0.4,
      imageLoaderLimit: 16,
      maxTilesPerFrame: 16,
      timeout: 120_000,
      maxZoomPixelRatio: 8,
      minZoomImageRatio: 1,
      visibilityRatio: 1,
      zoomPerClick: 1.5,
      zoomPerScroll: 1.5,
      gestureSettingsMouse: { clickToZoom: false, dblClickToZoom: true, flickEnabled: false },
    })
    expect(opened({ still: true }).viewer.options.animationTime).toBe(0)
  })

  it('reads the descriptor through the app’s client, and adds the picture from it', async () => {
    const { viewer, asked } = opened()
    await until(() => expect(viewer.added).toHaveLength(1))
    expect(asked.map((one) => [one.path, one.headers.get('Accept')])).toEqual([
      ['/api/v1/captures/abc/artifacts/mosaic.dzi', 'application/xml'],
    ])
    // 3000 × 2000, its top level 12: the levels under 8 are one tile each, and none is drawn.
    expect(viewer.source()).toMatchObject({
      width: 3000,
      height: 2000,
      tileSize: 254,
      tileOverlap: 1,
      minLevel: 8,
    })
    expect(viewer.source().getTileUrl(12, 3, 1)).toBe(`http://tetera.test${TILES}12/3_1.jpeg`)
    // A picture smaller than a tile has all its levels.
    const small = opened({ descriptor: dzi(100, 60) })
    await until(() => expect(small.viewer.added).toHaveLength(1))
    expect(small.viewer.source().minLevel).toBe(7)
  })

  it('shows the picture once its first view’s tiles have come, and tells its scale', async () => {
    const { viewer, item, told } = await added()
    item.raise('fully-loaded-change', { fullyLoaded: false })
    expect(told.shown).toEqual([])
    expect(told.sharp).toEqual([false])
    // The library's zoom of 4 is 2 CSS pixels to one of the picture's.
    item.raise('fully-loaded-change', { fullyLoaded: true })
    expect(told.shown).toEqual([{ width: 3000, height: 2000 }])
    expect(told.sharp).toEqual([false, true])
    expect(told.views).toEqual([2])
    // From twice its pixels, each is drawn as its square; below, smoothly again.
    expect(viewer.smoothing).toEqual([false])
    viewer.zoom = 1
    viewer.raise('update-viewport')
    expect(told.views).toEqual([2, 0.5])
    expect(viewer.smoothing).toEqual([false, true])
    // A box not laid out yet gives no zoom: nothing is told.
    viewer.zoom = Number.NaN
    viewer.raise('update-viewport')
    expect(told.views).toEqual([2, 0.5])
    // Shown once: sharp, or not, as the tiles come.
    item.raise('fully-loaded-change', { fullyLoaded: false })
    item.raise('fully-loaded-change', { fullyLoaded: true })
    expect(told.shown).toHaveLength(1)
    expect(told.sharp).toEqual([false, true, false, true])
  })

  it('fetches each tile through the app’s client, with the token where one is asked for', async () => {
    const { viewer, asked, tiles } = await added({ token: SECRET })
    expect(asked[0]?.headers.get('Authorization')).toBe(`Bearer ${SECRET}`)
    const { ended } = viewer.download(12, 1, 0)
    await until(() => expect(ended).toEqual([['finished', 'rasterBlob', true]]))
    expect(tiles().map((one) => [one.path, one.headers.get('Authorization')])).toEqual([
      [`${TILES}12/1_0.jpeg`, `Bearer ${SECRET}`],
    ])
    expect(tiles()[0]?.headers.get('Accept')).toBe('image/*')
  })

  it('asks the service for four tiles at once, however many the library has on their way', async () => {
    const { viewer, holding, answers, tiles } = await added()
    const columns = [0, 1, 2, 3, 4, 5]
    for (const column of columns) holding.add(`${TILES}12/${column}_0.jpeg`)
    const jobs = columns.map((column) => viewer.download(12, column, 0))
    await until(() => expect(tiles()).toHaveLength(AT_ONCE))
    expect(tiles().map((one) => one.path)).toEqual(
      [0, 1, 2, 3].map((column) => `${TILES}12/${column}_0.jpeg`),
    )
    // One answered, the next is asked; and so on, in their order.
    answers.get(`${TILES}12/1_0.jpeg`)?.()
    await until(() => expect(tiles()).toHaveLength(5))
    expect(tiles().at(-1)?.path).toBe(`${TILES}12/4_0.jpeg`)
    for (const column of [0, 2, 3, 4]) answers.get(`${TILES}12/${column}_0.jpeg`)?.()
    await until(() => expect(tiles()).toHaveLength(6))
    answers.get(`${TILES}12/5_0.jpeg`)?.()
    await until(() =>
      expect(jobs.map(({ ended }) => ended)).toEqual(
        columns.map(() => [['finished', 'rasterBlob', true]]),
      ),
    )
  })

  it('takes turns, passing each on to the next waiting, never more out than its most', async () => {
    const { take, give } = turns(2)
    const order: string[] = []
    const one = (name: string) => take().then(() => order.push(name))
    void one('a')
    void one('b')
    void one('c')
    await until(() => expect(order).toEqual(['a', 'b']))
    give()
    // Passed on, not freed: one taken meanwhile waits behind it.
    void one('d')
    await until(() => expect(order).toEqual(['a', 'b', 'c']))
    give()
    give()
    await until(() => expect(order).toEqual(['a', 'b', 'c', 'd']))
    // Freed with none waiting: the next goes at once.
    give()
    void one('e')
    await until(() => expect(order).toEqual(['a', 'b', 'c', 'd', 'e']))
  })

  it('lets every tile go as it closes, their requests with them, and says nothing of them', async () => {
    const { zoom, viewer, holding, tiles, told } = await added()
    for (const column of [0, 1, 2, 3, 4, 5]) holding.add(`${TILES}12/${column}_0.jpeg`)
    const jobs = [0, 1, 2, 3, 4, 5].map((column) => viewer.download(12, column, 0))
    await until(() => expect(tiles()).toHaveLength(AT_ONCE))
    zoom.close()
    expect(viewer.destroyed).toBe(true)
    expect(tiles().every((one) => one.signal?.aborted === true)).toBe(true)
    await until(() =>
      expect(jobs.map(({ ended }) => ended)).toEqual(jobs.map(() => [['failed', LET_GO]])),
    )
    // None waiting for its turn was asked after.
    expect(tiles()).toHaveLength(AT_ONCE)
    // A job the library starts after, as it empties its queue, ends at once.
    expect(viewer.download(12, 6, 0).ended).toEqual([['failed', LET_GO]])
    expect(told.failed).toEqual([])
    // The library says in its console that each failed to load: not so, for these.
    fake.library.console.error('Tile %s failed to load: %s - error: %s', 'x', 'y', LET_GO)
    fake.library.console.error('Tile %s failed to load: %s - error: %s', 'x', 'y', 'refused')
    expect(fake.errors).toEqual([['Tile %s failed to load: %s - error: %s', 'x', 'y', 'refused']])
  })

  it('gives up a tile the library gives up on, its request with it', async () => {
    const { viewer, holding, tiles, told } = await added()
    holding.add(`${TILES}12/0_0.jpeg`)
    const { job, ended } = viewer.download(12, 0, 0)
    await until(() => expect(tiles()).toHaveLength(1))
    viewer.source().downloadTileAbort(job)
    expect(tiles()[0]?.signal?.aborted).toBe(true)
    await until(() => expect(ended).toEqual([['failed', LET_GO]]))
    expect(told.failed).toEqual([])
  })

  it('says a picture it can’t have, and leaves nothing of it', async () => {
    const refused = opened({ descriptor: problem(404, 'Not Found', 'no such artifact') })
    await until(() => expect(refused.told.failed).toEqual(['no such artifact']))
    expect(refused.told.shown).toEqual([undefined])
    expect(refused.viewer.added).toEqual([])

    const unread = opened({ descriptor: '<html>a page</html>' })
    await until(() =>
      expect(unread.told.failed).toEqual(['its descriptor isn’t a deep-zoom picture’s']),
    )
    expect(unread.told.shown).toEqual([undefined])

    // One the library can't open.
    const broken = opened()
    await until(() => expect(broken.viewer.added).toHaveLength(1))
    broken.viewer.added[0]?.options.error({ message: 'it can’t be drawn' })
    expect(broken.told.failed).toEqual(['it can’t be drawn'])
    expect(broken.told.shown).toEqual([undefined])
  })

  it('lets the picture go if a tile of its first view can’t be had; once shown, it stays', async () => {
    const first = await added()
    first.refusing.add(`${TILES}8/0_0.jpeg`)
    first.holding.add(`${TILES}12/0_0.jpeg`)
    const waiting = first.viewer.download(12, 0, 0)
    const refused = first.viewer.download(8, 0, 0)
    await until(() => expect(refused.ended).toEqual([['failed', 'no such tile']]))
    expect(first.told.failed).toEqual(['no such tile'])
    expect(first.told.shown).toEqual([undefined])
    expect(first.viewer.removed).toEqual([first.item])
    // The rest of its requests let go with it.
    expect(first.tiles()[0]?.signal?.aborted).toBe(true)
    await until(() => expect(waiting.ended).toEqual([['failed', LET_GO]]))

    const shown = await added()
    shown.item.raise('fully-loaded-change', { fullyLoaded: true })
    shown.refusing.add(`${TILES}12/2_1.jpeg`)
    const { ended } = shown.viewer.download(12, 2, 1)
    await until(() => expect(ended).toEqual([['failed', 'no such tile']]))
    expect(shown.told.failed).toEqual(['no such tile'])
    expect(shown.told.shown).toEqual([{ width: 3000, height: 2000 }])
    expect(shown.viewer.removed).toEqual([])
  })

  it('zooms about the middle, pans by CSS pixels and shows all of it, as asked', async () => {
    const { zoom, viewer } = await added()
    zoom.zoomBy(1.5)
    // The picture moved right and up: the view left and down, a hundred pixels to a unit.
    zoom.panBy(48, -24)
    zoom.home()
    expect(viewer.calls).toEqual([
      ['zoomBy', 1.5],
      ['constrained'],
      ['panBy', -0.48, 0.24],
      ['constrained'],
      ['home'],
    ])
  })

  it('shows all of the picture again as its box changes size, if it showed all of it', async () => {
    const { viewer } = await added()
    viewer.raise('update-viewport')
    viewer.raise('resize')
    // The library kept the view's width: the box made shorter loses the top and bottom.
    viewer.bounds = { x: 0.05, y: -0.05, width: 0.9, height: 0.7 }
    viewer.calls.length = 0
    viewer.raise('update-viewport')
    expect(viewer.calls).toEqual([['home', 'at once']])
    viewer.calls.length = 0
    viewer.raise('update-viewport')
    expect(viewer.calls).toEqual([])
    // A nearer view, as the box changes: as the library leaves it.
    viewer.bounds = { x: 0.2, y: 0.1, width: 0.5, height: 0.4 }
    viewer.raise('update-viewport')
    viewer.raise('resize')
    viewer.raise('update-viewport')
    expect(viewer.calls).toEqual([])
  })
})
