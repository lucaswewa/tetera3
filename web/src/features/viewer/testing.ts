// The deep-zoom viewer in a unit test (P4.09), after Tetera's test of its wrapper: OpenSeadragon
// by hand, as the wrapper sees it, each viewer made and each picture added to it, and what its
// console said; a test mocks the library with it, `vi.mock('openseadragon', library)`. happy-dom
// draws nothing, so nothing of the library's own is needed.

/** A handler of one of the library's events. */
type Handler = (event: Record<string, unknown>) => void

/** What adds handlers for events, and raises them as a test says. */
class Handlers {
  readonly handlers: Record<string, Handler[]> = {}

  addHandler(name: string, handler: Handler): void {
    ;(this.handlers[name] ??= []).push(handler)
  }

  /** Event `name` happened, with `event`: told to each of its handlers. */
  raise(name: string, event: Record<string, unknown> = {}): void {
    for (const handler of this.handlers[name] ?? []) handler(event)
  }
}

/** A picture added to a viewer, a TiledImage by hand. */
export class FakeItem extends Handlers {
  /** How many CSS pixels one of the picture's spans, for each of the viewport's zoom. */
  perZoom = 0.5

  constructor(readonly source: FakeSource) {
    super()
  }

  viewportToImageZoom(zoom: number): number {
    return zoom * this.perZoom
  }
}

/** A tile's download, as the library starts it. */
export interface FakeJob {
  readonly src: string
  finish(data: unknown, request: null, type: string): void
  fail(why: string, request: null): void
}

/** A tile source, as the wrapper makes and fills it. */
export interface FakeSource {
  readonly width: number
  readonly height: number
  readonly tileSize: number
  readonly tileOverlap: number
  readonly minLevel: number
  getTileUrl(level: number, column: number, row: number): string
  downloadTileStart(job: FakeJob): void
  downloadTileAbort(job: FakeJob): void
}

/** What the wrapper asked of a viewer, in order. */
export type Call = readonly unknown[]

/** A picture asked to be added: its options, and the item, once the test has added it. */
export interface Added {
  readonly options: {
    readonly tileSource: FakeSource
    readonly success: (event: { item: FakeItem }) => void
    readonly error: (event: { message?: string }) => void
  }
  item?: FakeItem
}

/** A viewer by hand: what it was made with, asked, and drawn. */
export class FakeViewer extends Handlers {
  readonly added: Added[] = []
  readonly calls: Call[] = []
  readonly removed: FakeItem[] = []
  destroyed = false
  /** The viewport's zoom, as the library says it. */
  zoom = 4
  /** The view's bounds: the whole picture's, as `home` shows it, unless a test moves them. */
  bounds = { x: 0, y: -0.1, width: 1, height: 0.8 }
  /** Each time the drawing's smoothing was turned on or off. */
  readonly smoothing: boolean[] = []
  readonly drawer = {
    setImageSmoothingEnabled: (smooth: boolean) => this.smoothing.push(smooth),
  }
  readonly world = {
    removeItem: (item: FakeItem) => {
      this.removed.push(item)
    },
  }
  readonly viewport = {
    zoomBy: (by: number) => {
      this.calls.push(['zoomBy', by])
      return { applyConstraints: () => this.calls.push(['constrained']) }
    },
    panBy: (by: { x: number; y: number }) => {
      // -0 said as 0: a pan along one axis alone.
      this.calls.push(['panBy', by.x + 0, by.y + 0])
      return { applyConstraints: () => this.calls.push(['constrained']) }
    },
    /** A hundred CSS pixels to one of the viewport's units. */
    deltaPointsFromPixels: ({ x, y }: { x: number; y: number }) => ({ x: x / 100, y: y / 100 }),
    goHome: (immediately?: boolean) =>
      this.calls.push(immediately === true ? ['home', 'at once'] : ['home']),
    getZoom: () => this.zoom,
    getBounds: () => this.bounds,
    getHomeBounds: () => ({ x: 0, y: -0.1, width: 1, height: 0.8 }),
  }

  constructor(readonly options: Record<string, unknown>) {
    super()
  }

  addTiledImage(options: Added['options']): void {
    this.added.push({ options })
  }

  destroy(): void {
    this.destroyed = true
  }

  /** The library has added picture `n`, as it does once it has its source: the item. */
  add(n = 0): FakeItem {
    const added = this.added[n]
    if (added === undefined) throw new Error(`no picture ${n} was asked for`)
    const item = new FakeItem(added.options.tileSource)
    added.item = item
    added.options.success({ item })
    return item
  }

  /** Picture `n`'s source. */
  source(n = 0): FakeSource {
    const added = this.added[n]
    if (added === undefined) throw new Error(`no picture ${n} was asked for`)
    return added.options.tileSource
  }

  /** The library starts tile `column`, `row` of `level` of picture `n`: how its job ended. */
  download(level: number, column: number, row: number, n = 0) {
    const source = this.source(n)
    const ended: unknown[][] = []
    const job: FakeJob = {
      src: source.getTileUrl(level, column, row),
      finish: (data, _, type) => ended.push(['finished', type, data instanceof Blob]),
      fail: (why) => ended.push(['failed', why]),
    }
    source.downloadTileStart(job)
    return { job, ended }
  }
}

/** Every viewer made, in order, and what the library's console said. */
export const fake = {
  viewers: [] as FakeViewer[],
  errors: [] as unknown[][],
  /** The library as the wrapper left it: its console, the wrapper's. */
  library: undefined as unknown as { console: Pick<Console, 'error'> },
}

/** The last viewer made; throws if none was. */
export function lastViewer(): FakeViewer {
  const viewer = fake.viewers.at(-1)
  if (viewer === undefined) throw new Error('no viewer was made')
  return viewer
}

/** The library's module, by hand: a test's `vi.mock('openseadragon', library)`. */
export function library() {
  const OpenSeadragon = Object.assign(
    (options: Record<string, unknown>) => {
      const viewer = new FakeViewer(options)
      fake.viewers.push(viewer)
      return viewer
    },
    {
      TileSource: class {
        constructor(options: Record<string, unknown>) {
          Object.assign(this, options)
        }
      },
      Point: class {
        constructor(
          readonly x: number,
          readonly y: number,
        ) {}
      },
      console: { error: (...args: unknown[]) => fake.errors.push(args) },
    },
  )
  fake.library = OpenSeadragon
  return { default: OpenSeadragon }
}

/**
 * A DZI descriptor for a picture of `width` by `height`, as P4.04's stitch writes one
 * (`tetera-stitch`'s `Geometry::descriptor`), byte for byte.
 */
export function dzi(width: number, height: number): string {
  return (
    '<?xml version="1.0" encoding="UTF-8"?>\n' +
    '<Image xmlns="http://schemas.microsoft.com/deepzoom/2008" Format="jpeg" Overlap="1" ' +
    `TileSize="254">\n  <Size Width="${width}" Height="${height}"/>\n</Image>\n`
  )
}
