/**
 * A deep-zoom picture on the page (P4.09): OpenSeadragon, wrapped, after Tetera's `deepZoom.ts`.
 * No other module imports the library (`imports.test.ts` holds that), so its ways stay here.
 *
 * - **Its own buttons and keys are off:** the Gallery's viewer has its own, which follow the theme,
 *   and the same for every picture it shows. The wheel, a drag and a double-click are the library's,
 *   and its navigator, where the view is in the whole.
 * - **The descriptor and each tile come through the app's client,** with the service's token where
 *   the lab's network asks for one (ADR-0033): a URL the library fetched itself would carry none.
 *   A refusal is then said in the service's words.
 * - **A few tiles are asked at once,** `AT_ONCE`, fewer than the browser's six connections to the
 *   service, so that nothing else the page asks waits behind them.
 * - **A picture let go,** as the viewer closes, **lets its tiles go,** their requests with them.
 * - **Nearer than twice its pixels,** each pixel is drawn as the square it is, as P1.27's zoom
 *   draws one (`ZoomPan.vue`); smaller, smoothly, as a picture made smaller should be.
 */
import OpenSeadragon from 'openseadragon'
import { messageOf, type Client } from '../../api'
import { readDescriptor, tileUrl, tilesFolder, topLevel, type Descriptor } from './descriptor'

/** A picture's size, in its own pixels. */
export interface Size {
  readonly width: number
  readonly height: number
}

/** What the viewer tells, as it happens. */
export interface Told {
  /** The view moved or zoomed: how many CSS pixels one of the picture's pixels spans. */
  view(scale: number): void
  /** The picture is shown, the tiles of its first view come, at its size; or it can't be. */
  shown(size: Size | undefined): void
  /** Why the picture, or a tile of it, couldn't be had. */
  failed(why: string): void
  /** Whether every tile the view wants has come: as it changes, and as the picture is shown. */
  sharp(now: boolean): void
}

/** What a viewer can be asked. */
export interface DeepZoomView {
  /** Nearer by `by`, or farther for less than 1, about the middle. */
  zoomBy(by: number): void
  /** The picture moved by `x` and `y` CSS pixels: rightwards and downwards for more than 0. */
  panBy(x: number, y: number): void
  /** All of the picture, as large as fits. */
  home(): void
  /** Lets everything go: the library's viewer, and every request still on its way. */
  close(): void
}

/** How the viewer zooms and moves. */
export interface Ways {
  /** For one who asks for less motion: no animation. */
  readonly still: boolean
  /** How much a double-click or a notch of the wheel zooms. */
  readonly step: number
  /** The most CSS pixels one of the picture's pixels is drawn on, each way. */
  readonly mostPixels: number
}

/** Deep Zoom's level at which any picture fits a tile of 254: those under it are the same, smaller. */
export const COARSEST = 8

/**
 * How many tiles are asked of the service at once: fewer than the six connections a browser
 * opens to it, so that no other call waits behind them (Tetera's).
 */
export const AT_ONCE = 4

/**
 * How many tiles the library has on their way at once, and starts for each frame it draws. In
 * 6.1.1 a tile is on its way until it is drawn, a frame after it came, so a limit of `AT_ONCE`
 * asked for four a frame: Tetera measured a view coming sharp in 160 to 190 ms that way, and in 38
 * to 81 ms at sixteen. The service is still asked `AT_ONCE` at a time, by the wrapper's turns.
 */
export const ON_THEIR_WAY = 16

/**
 * How long the library waits for a tile, ms, from when it starts it. Its default, 30 s, counts the
 * wait for a turn too; the client bounds each request itself (`TIME_LIMIT`).
 */
export const TILE_TIMEOUT = 120_000

/** The scale, CSS pixels to one of the picture's, from which a pixel is drawn as its square. */
export const SQUARES = 2

/** What a tile's job is failed with when its picture has been let go: not a failure. */
export const LET_GO = 'let go'

/**
 * Turns at something, `most` at once: `take` waits for one, and `give` passes it on to the next
 * waiting, or frees it. Passed on, not freed and taken again, so that none is taken between.
 */
export function turns(most: number) {
  let out = 0
  const waiting: (() => void)[] = []
  return {
    take: (): Promise<void> => {
      if (out < most) {
        out += 1
        return Promise.resolve()
      }
      return new Promise((go) => waiting.push(go))
    },
    give: (): void => {
      const next = waiting.shift()
      if (next === undefined) out -= 1
      else next()
    },
  }
}

// The library says in its console, which is the browser's, that each tile it didn't get failed
// to load. One whose picture was let go didn't fail; and the library starts the jobs left in its
// queue after, which end at once. Its console is given one of its own that leaves those out, and
// says every other.
const library = OpenSeadragon as unknown as { console: Console }
const said = library.console
library.console = {
  ...said,
  error: (...args: unknown[]) => {
    if (!args.includes(LET_GO)) said.error(...args)
  },
}

/** A picture's tile source: its size and tiles as `descriptor` says, fetched by `download`. */
function sourceOf(
  descriptor: Descriptor,
  folder: URL,
  download: (job: OpenSeadragon.ImageJob) => void,
): OpenSeadragon.TileSource {
  const { width, height, tileSize, overlap, format } = descriptor
  const source = new OpenSeadragon.TileSource({
    width,
    height,
    tileSize,
    tileOverlap: overlap,
    // The levels under the coarsest are all one tile, each smaller: none is ever drawn.
    minLevel: Math.min(COARSEST, topLevel(descriptor)),
  })
  source.getTileUrl = (level, column, row) => tileUrl(folder, level, column, row, format)
  source.downloadTileStart = download
  return source
}

/**
 * The picture whose descriptor is at `at`, in a viewer in `element`, fetched by `client`, as
 * `ways` say; what it does is told to `told`.
 */
export function openDeepZoom(
  element: HTMLElement,
  client: Client,
  at: URL,
  told: Told,
  ways: Ways,
): DeepZoomView {
  const viewer = OpenSeadragon({
    element,
    drawer: 'canvas',
    // The viewer's dialog takes the focus and the keys, not the library's canvas.
    tabIndex: -1,
    keyboardNavEnabled: false,
    showNavigationControl: false,
    showNavigator: true,
    navigatorPosition: 'TOP_RIGHT',
    // Shown whole, as the theme draws it (DeepZoom.vue): the library's own fades it, and dims it.
    navigatorAutoFade: false,
    navigatorOpacity: 1,
    animationTime: ways.still ? 0 : 0.4,
    imageLoaderLimit: ON_THEIR_WAY,
    maxTilesPerFrame: ON_THEIR_WAY,
    timeout: TILE_TIMEOUT,
    maxZoomPixelRatio: ways.mostPixels,
    // Out as far as all of it, and its edges held, as P1.27's zoom holds them.
    minZoomImageRatio: 1,
    visibilityRatio: 1,
    constrainDuringPan: true,
    zoomPerClick: ways.step,
    zoomPerScroll: ways.step,
    gestureSettingsMouse: { clickToZoom: false, dblClickToZoom: true, flickEnabled: false },
  })
  /** Ends every request of the picture's, as it is let go. */
  const stop = new AbortController()
  /** Each tile's own request, while it is on its way. */
  const asked = new Map<OpenSeadragon.ImageJob, AbortController>()
  const asking = turns(AT_ONCE)
  let item: OpenSeadragon.TiledImage | undefined
  let size: Size | undefined
  let shown = false

  /** Whether the pictures are drawn smoothly: as the library starts. */
  let smooth = true
  /**
   * Whether the view shows all of the picture, as `home` does; and whether it did as the viewer's
   * box last changed size. The library keeps a view's width as its box changes, so all of it in a
   * box made shorter would lose its top and bottom: it is shown whole again (Tetera's).
   */
  let whole = true
  let wasWhole = false
  viewer.addHandler('resize', () => (wasWhole ||= whole))
  const tell = () => {
    if (item === undefined) return
    if (wasWhole) {
      wasWhole = false
      viewer.viewport.goHome(true)
    }
    const [now, home] = [viewer.viewport.getBounds(true), viewer.viewport.getHomeBounds()]
    const near = (a: number, b: number) => Math.abs(a - b) <= 1e-6 * home.width
    whole = (['x', 'y', 'width', 'height'] as const).every((side) => near(now[side], home[side]))
    const scale = item.viewportToImageZoom(viewer.viewport.getZoom(true))
    // A box not yet laid out, of no size, gives the library a zoom of NaN: nothing to tell.
    if (!Number.isFinite(scale)) return
    if (scale < SQUARES !== smooth) {
      smooth = scale < SQUARES
      viewer.drawer.setImageSmoothingEnabled(smooth)
    }
    told.view(scale)
  }
  viewer.addHandler('update-viewport', tell)

  /** The picture can't be shown: `reason` said, and nothing left of it. */
  function fail(reason: string): void {
    told.failed(reason)
    if (shown) return
    stop.abort()
    for (const request of asked.values()) request.abort()
    if (item !== undefined) viewer.world.removeItem(item)
    item = undefined
    told.shown(undefined)
  }

  /** The library's tile `job`, fetched through the client in its turn. */
  function download(job: OpenSeadragon.ImageJob): void {
    if (stop.signal.aborted) return job.fail(LET_GO, null)
    const request = new AbortController()
    asked.set(job, request)
    const got = asking
      .take()
      .then(() => {
        if (request.signal.aborted) throw new Error(LET_GO)
        const url = new URL(job.src)
        return client.call(url, { accept: 'image/*', signal: request.signal }, (r) => r.blob())
      })
      .finally(asking.give)
    got.then(
      (blob) => {
        asked.delete(job)
        job.finish(blob, null, 'rasterBlob')
      },
      (e: unknown) => {
        asked.delete(job)
        if (request.signal.aborted) return job.fail(LET_GO, null)
        job.fail(messageOf(e), null)
        fail(messageOf(e))
      },
    )
  }

  /** The descriptor read, and the picture added to the viewer with its tiles. */
  async function open(): Promise<void> {
    let descriptor: Descriptor
    try {
      const text = await client.call(
        at,
        { accept: 'application/xml', signal: stop.signal },
        (response) => response.text(),
      )
      descriptor = readDescriptor(text)
    } catch (e) {
      if (!stop.signal.aborted) fail(messageOf(e))
      return
    }
    if (stop.signal.aborted) return
    size = { width: descriptor.width, height: descriptor.height }
    const source = sourceOf(descriptor, tilesFolder(at), download)
    // A tile the library gives up on, as one that ran past its time: its request ends too.
    source.downloadTileAbort = (job) => asked.get(job)?.abort()
    viewer.addTiledImage({
      tileSource: source,
      success: (event) => {
        const { item: added } = event as unknown as { item: OpenSeadragon.TiledImage }
        if (stop.signal.aborted) return viewer.world.removeItem(added)
        item = added
        added.addHandler('fully-loaded-change', ({ fullyLoaded }) => {
          if (item !== added) return
          if (fullyLoaded && !shown) {
            shown = true
            told.shown(size)
            tell()
          }
          told.sharp(fullyLoaded)
        })
      },
      error: (event) => {
        const { message } = event as unknown as { message?: string }
        if (!stop.signal.aborted) fail(message ?? 'the library couldn’t open it')
      },
    })
  }
  void open()

  return {
    zoomBy(by: number): void {
      viewer.viewport.zoomBy(by).applyConstraints()
    },
    panBy(x: number, y: number): void {
      const by = viewer.viewport.deltaPointsFromPixels(new OpenSeadragon.Point(-x, -y))
      viewer.viewport.panBy(by).applyConstraints()
    },
    home(): void {
      viewer.viewport.goHome()
    },
    close(): void {
      stop.abort()
      for (const request of asked.values()) request.abort()
      asked.clear()
      viewer.destroy()
    },
  }
}
