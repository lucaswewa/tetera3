/**
 * A deep-zoom picture's descriptor (P4.09), as P4.04's stitch writes it (ADR-0052) and
 * OpenSeadragon reads it: a DZI file,
 * `<Image Format="jpeg" Overlap="1" TileSize="254"><Size Width=".." Height=".."/></Image>`, in
 * Deep Zoom's namespace. Its tiles are beside it, in the folder named by its own name less its
 * extension, with `_files` after it (ADR-0047): `mosaic.dzi`'s are
 * `mosaic_files/<level>/<column>_<row>.jpeg`.
 */

/** What a descriptor says: the picture's size, its tiles' side and overlap, and their format. */
export interface Descriptor {
  /** The picture's width, in its pixels. */
  readonly width: number
  /** The picture's height, in its pixels. */
  readonly height: number
  /** A tile's own side, without its overlap, in pixels. */
  readonly tileSize: number
  /** How many pixels of each neighbour a tile holds besides its own. */
  readonly overlap: number
  /** The tiles' format, their files' extension: `jpeg`. */
  readonly format: string
}

/** The namespace of a Deep Zoom descriptor's elements. */
export const DEEP_ZOOM = 'http://schemas.microsoft.com/deepzoom/2008'

/** `element`'s attribute `name`, a whole number of at least `least`. */
function whole(element: Element, name: string, least: number): number {
  const said = element.getAttribute(name)
  const value = said === null ? Number.NaN : Number(said)
  if (!Number.isInteger(value) || value < least) {
    throw new Error(`its ${name} is ${said === null ? 'missing' : `“${said}”`}`)
  }
  return value
}

/**
 * The descriptor `text` says: what it is, or an error that says what is wrong with it, as the
 * sentence after "The picture can’t be shown:".
 */
export function readDescriptor(text: string): Descriptor {
  const document = new DOMParser().parseFromString(text, 'application/xml')
  const image = document.documentElement
  if (
    image === null ||
    image.localName !== 'Image' ||
    document.getElementsByTagName('parsererror').length > 0
  ) {
    throw new Error('its descriptor isn’t a deep-zoom picture’s')
  }
  const size = [...image.children].find((child) => child.localName === 'Size')
  if (size === undefined) throw new Error('its descriptor gives no size')
  const format = image.getAttribute('Format') ?? ''
  if (!/^[a-z0-9]+$/i.test(format)) {
    throw new Error(`its tiles’ format is ${format === '' ? 'missing' : `“${format}”`}`)
  }
  return {
    width: whole(size, 'Width', 1),
    height: whole(size, 'Height', 1),
    tileSize: whole(image, 'TileSize', 1),
    overlap: whole(image, 'Overlap', 0),
    format: format.toLowerCase(),
  }
}

/** The folder of the tiles of the descriptor at `descriptor`: its name less its extension, `_files`. */
export function tilesFolder(descriptor: URL): URL {
  const folder = new URL(descriptor.href)
  folder.search = ''
  folder.hash = ''
  const path = folder.pathname
  const slash = path.lastIndexOf('/')
  const name = path.slice(slash + 1)
  const dot = name.lastIndexOf('.')
  const stem = dot > 0 ? name.slice(0, dot) : name
  folder.pathname = `${path.slice(0, slash + 1)}${stem}_files/`
  return folder
}

/** Where tile `column`, `row` of `level` is, in `folder`, as `format`. */
export function tileUrl(
  folder: URL,
  level: number,
  column: number,
  row: number,
  format: string,
): string {
  return new URL(`${level}/${column}_${row}.${format}`, folder).href
}

/** The top level, the picture itself: each level below is the one above halved, down to a pixel. */
export function topLevel({ width, height }: Pick<Descriptor, 'width' | 'height'>): number {
  return Math.ceil(Math.log2(Math.max(width, height)))
}
