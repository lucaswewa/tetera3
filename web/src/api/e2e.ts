/**
 * What the end-to-end tests run in the browser (web/e2e/api, ADR-0022): the client as a page
 * has it, its token among it, and the MJPEG reader with the browser's own JPEG decoder. A test loads it from the
 * dev server; nothing the app imports imports it, so it isn't in the build.
 */
import { Client } from './client'
import { Connection } from './connection'
import { watchFrames } from './frames'

/** The connection to the service, through the page's origin, started. */
export function connect(): Connection {
  const connection = new Connection(new Client())
  connection.start()
  return connection
}

/**
 * A client of the service, through the page's origin, as the app has one: its token, if the
 * service asks for one, kept in the page's local storage (ADR-0033).
 */
export function pageClient(): Client {
  return new Client()
}

/**
 * A JPEG of `width` by `height`, encoded in the page: of gradients, its pixels computed, as no
 * colour is written outside the tokens (src/theme/colours.test.ts).
 */
async function drawJpeg(width: number, height: number): Promise<Uint8Array<ArrayBuffer>> {
  const canvas = new OffscreenCanvas(width, height)
  const context = canvas.getContext('2d')
  if (context === null) throw new Error('the page has no 2D canvas')
  const pixels = new Uint8ClampedArray(width * height * 4)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const at = (y * width + x) * 4
      pixels.set(
        [(x * 255) / width, (y * 255) / height, ((x + y) * 128) / (width + height), 255],
        at,
      )
    }
  }
  context.putImageData(new ImageData(pixels, width, height), 0, 0)
  const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.9 })
  return new Uint8Array(await blob.arrayBuffer())
}

/** `parts`, end to end. */
function joined(parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> {
  const all = new Uint8Array(parts.reduce((length, part) => length + part.length, 0))
  let at = 0
  for (const part of parts) {
    all.set(part, at)
    at += part.length
  }
  return all
}

/**
 * The sizes the client's MJPEG reader shows, decoded by the browser, from a stream of JPEGs of
 * `sizes`: its body cut into chunks of `chunk` bytes, so that boundaries fall both within a
 * chunk and across chunks. The stream gives each JPEG once the one before has been shown, so
 * that none is dropped as an older frame.
 */
export async function showFrames(
  sizes: readonly (readonly [number, number])[],
  chunk = 7,
): Promise<[number, number][]> {
  const encoder = new TextEncoder()
  const parts = await Promise.all(
    sizes.map(async ([width, height]) => {
      const jpeg = await drawJpeg(width, height)
      const head = `--frame\r\nContent-Type: image/jpeg\r\nContent-Length: ${jpeg.length}\r\n\r\n`
      return joined([encoder.encode(head), jpeg, encoder.encode('\r\n')])
    }),
  )
  const chunks = parts.map((part) => {
    const cut: Uint8Array[] = []
    for (let at = 0; at < part.length; at += chunk) cut.push(part.subarray(at, at + chunk))
    return cut
  })
  const shown: [number, number][] = []
  let onShown: (() => void) | undefined
  let part = 0
  let index = 0
  const body = new ReadableStream<Uint8Array>({
    async pull(controller) {
      // All given: the stream stays open, as a camera's does, until the viewer leaves.
      if (part === chunks.length) return new Promise<void>(() => undefined)
      const parted = chunks[part]!
      controller.enqueue(parted[index]!)
      index += 1
      if (index < parted.length) return
      part += 1
      index = 0
      if (shown.length < part) await new Promise<void>((resolve) => (onShown = resolve))
    },
  })
  const client = new Client({
    root: 'http://tetera.test/api/v1/',
    fetch: () =>
      Promise.resolve(
        new Response(body, {
          headers: { 'Content-Type': 'multipart/x-mixed-replace; boundary=frame' },
        }),
      ),
  })
  return new Promise((resolve) => {
    const leave = watchFrames(client, client.url('camera/preview'), {
      onFrame: (frame) => {
        shown.push([frame.width, frame.height])
        onShown?.()
        if (shown.length === sizes.length) {
          leave()
          resolve(shown)
        }
      },
    })
  })
}
