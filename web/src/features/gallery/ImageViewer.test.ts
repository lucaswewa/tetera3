// The Gallery's viewer (P1.27), after microscope's test of its image viewer: a frame's preview, or
// its raw pixels drawn where it has none; zoomed and panned by its buttons, its keys and the
// pointer; a dataset's frames gone through and played; a picture an image viewer names; deep zoom
// said to come later; what failed, said; Escape, or its button, closing it; and on a microscope
// that asks for its token, the picture fetched with it (P2.22, ADR-0033).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { ROOT } from '../../api/testing'
import { press, until } from '../../ui/testing'
import { Observers } from '../live-image/testing'
import type { Entry } from './cards'
import ImageViewer from './ImageViewer.vue'
import { SECONDS } from './playback'
import { GalleryService, datasetId, entry, mountGallery, type MountedGallery } from './testing'

const mounted: MountedGallery[] = []
let observers: Observers

/** What the canvas was given to draw, by a context by hand: happy-dom draws nothing. */
const painted: { width: number; height: number; data: number[] }[] = []

/** A 2D context by hand, that keeps what `canvas` is given to draw. */
function paintingOn(canvas: HTMLCanvasElement): CanvasRenderingContext2D {
  return {
    createImageData: (width: number, height: number) => ({
      width,
      height,
      data: new Uint8ClampedArray(width * height * 4),
    }),
    putImageData: (image: { data: Uint8ClampedArray }) => {
      painted.push({ width: canvas.width, height: canvas.height, data: [...image.data] })
    },
  } as unknown as CanvasRenderingContext2D
}

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  observers = new Observers()
  painted.length = 0
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(function (
    this: HTMLCanvasElement,
  ) {
    return paintingOn(this)
  } as unknown as HTMLCanvasElement['getContext'])
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  document.body.innerHTML = ''
  // A test given the token kept it in the page's storage, as the browser does.
  localStorage.clear()
})

function view(service: GalleryService, shown: Entry): MountedGallery {
  const m = mountGallery(service, ImageViewer, { entry: shown, root: new URL(ROOT) })
  mounted.push(m)
  return m
}

/** The picture drawn has loaded, `width` by `height`. */
function load(m: MountedGallery, width = 400, height = 300) {
  const image = m.find<HTMLImageElement>('.viewer img')
  Object.defineProperty(image, 'naturalWidth', { configurable: true, value: width })
  Object.defineProperty(image, 'naturalHeight', { configurable: true, value: height })
  image.dispatchEvent(new Event('load'))
  return image
}

/** The wheel turned by `deltaY` at `x`, `y`: happy-dom's own leaves out where the pointer is. */
function wheel(deltaY: number, x: number, y: number): WheelEvent {
  const event = new WheelEvent('wheel', { deltaY, cancelable: true })
  Object.defineProperties(event, { clientX: { value: x }, clientY: { value: y } })
  return event
}

const button = (m: MountedGallery, label: string) =>
  m.find<HTMLButtonElement>(`.viewer button[aria-label="${label}"]`)
const layer = (m: MountedGallery) => m.find('.viewer .layer').style.transform
const status = (m: MountedGallery) => m.all('.viewer .message').map((e) => e.textContent?.trim())

describe('the viewer', () => {
  it('shows a frame’s preview, and zooms and pans it', async () => {
    const service = new GalleryService([entry(1)])
    const m = view(service, entry(1))
    const viewer = m.find('.viewer')
    expect(viewer.getAttribute('role')).toBe('dialog')
    expect(m.find(`#${viewer.getAttribute('aria-labelledby') ?? ''}`).textContent).toBe('Capture 1')
    expect(document.activeElement).toBe(viewer)
    expect(status(m)).toEqual(['Loading…'])
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    expect(service.inputs('details')).toEqual([{ dataset: datasetId(1) }])
    expect(service.inputs('frames')).toEqual([{ dataset: datasetId(1), from: 0, count: 100 }])
    const image = m.find<HTMLImageElement>('.viewer img')
    expect(image.getAttribute('src')).toBe(
      `http://tetera.test/api/v1/captures/${datasetId(1)}/frames/0/preview`,
    )
    expect(image.getAttribute('alt')).toBe('Capture 1, frame 1 of 1')
    observers.resize(800, 600)
    load(m, 400, 300)
    await until(() => expect(status(m)).toEqual([]))
    // All of it, as large as fits.
    expect(layer(m)).toBe('translate(0px, 0px) scale(2)')
    expect(m.find('.viewer .scale').textContent).toBe('200%')
    // One frame: nothing to play.
    expect(m.all('.viewer .foot')).toHaveLength(0)

    button(m, 'Zoom in').click()
    await until(() => expect(layer(m)).toBe('translate(-200px, -150px) scale(3)'))
    expect(m.find('.viewer .layer').classList.contains('squares')).toBe(true)
    press(viewer, 'ArrowRight')
    await until(() => expect(layer(m)).toBe('translate(-248px, -150px) scale(3)'))
    press(viewer, 'ArrowDown')
    await until(() => expect(layer(m)).toBe('translate(-248px, -198px) scale(3)'))
    press(viewer, '-')
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
    press(viewer, '+')
    press(viewer, '0')
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
    button(m, 'Zoom in').click()
    button(m, 'Show all of it').click()
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
  })

  it('zooms about the pointer with the wheel and a double-click, and pans by a drag', async () => {
    const service = new GalleryService([entry(1)])
    const m = view(service, entry(1))
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    observers.resize(800, 600)
    load(m, 400, 300)
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
    const surface = m.find('.viewer .surface')
    surface.dispatchEvent(wheel(-100, 0, 0))
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(3)'))
    surface.dispatchEvent(wheel(100, 0, 0))
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
    surface.dispatchEvent(new MouseEvent('dblclick', { clientX: 800, clientY: 600 }))
    await until(() => expect(layer(m)).toBe('translate(-400px, -300px) scale(3)'))
    const pointer = (type: string, x: number, y: number) =>
      surface.dispatchEvent(
        new PointerEvent(type, { pointerId: 1, button: 0, clientX: x, clientY: y }),
      )
    pointer('pointerdown', 500, 500)
    pointer('pointermove', 600, 550)
    await until(() => expect(layer(m)).toBe('translate(-300px, -250px) scale(3)'))
    expect(surface.classList.contains('dragging')).toBe(true)
    pointer('pointerup', 600, 550)
    pointer('pointermove', 900, 900)
    await nextTick()
    expect(layer(m)).toBe('translate(-300px, -250px) scale(3)')
    surface.dispatchEvent(
      new MouseEvent('dblclick', { clientX: 400, clientY: 300, shiftKey: true }),
    )
    await until(() => expect(layer(m)).toBe('translate(0px, 0px) scale(2)'))
  })

  it('draws a frame from its raw pixels where it has no preview', async () => {
    const service = new GalleryService([entry(1)])
    service.previews.set(datasetId(1), () => false)
    const m = view(service, entry(1))
    await until(() => expect(painted).toHaveLength(1))
    expect(service.server.requests(`GET /api/v1/captures/${datasetId(1)}/frames/0`)).toHaveLength(1)
    // The fake service's 4 × 2 mono8 frame 0: byte i is 16 i.
    const [drawn] = painted
    expect([drawn?.width, drawn?.height]).toEqual([4, 2])
    expect(drawn?.data.slice(0, 8)).toEqual([0, 0, 0, 255, 16, 16, 16, 255])
    const canvas = m.find('.viewer canvas')
    expect(canvas.getAttribute('role')).toBe('img')
    expect(canvas.getAttribute('aria-label')).toBe('Capture 1, frame 1 of 1')
    await until(() => expect(status(m)).toEqual([]))
  })

  it('shows the newest frame asked for, whatever order its pixels come in', async () => {
    const service = new GalleryService([entry(1, { kind: 'burst', frames: 3 })])
    service.previews.set(datasetId(1), () => false)
    const m = view(service, service.datasets[0] as Entry)
    await until(() => expect(painted).toHaveLength(1))
    const viewer = m.find('.viewer')
    // Frame 2's pixels are slow to come; frame 3's come at once.
    const release = service.hold('raw')
    press(viewer, '.')
    await until(() =>
      expect(service.server.requests(`GET /api/v1/captures/${datasetId(1)}/frames/1`)).toHaveLength(
        1,
      ),
    )
    press(viewer, '.')
    await until(() => expect(painted).toHaveLength(2))
    release()
    await vi.advanceTimersByTimeAsync(0)
    await nextTick()
    expect(painted).toHaveLength(2)
    // Frame 3's first byte is its number.
    expect(painted[1]?.data[0]).toBe(2)
    expect(m.find('.viewer .said').textContent).toBe('Frame 3 of 3')
  })

  it('keeps the newest frame’s preview, though an older frame’s pixels come after', async () => {
    const service = new GalleryService([entry(1, { kind: 'burst', frames: 3 })])
    service.previews.set(datasetId(1), (index) => index !== 1)
    const m = view(service, service.datasets[0] as Entry)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    const viewer = m.find('.viewer')
    const release = service.hold('raw')
    press(viewer, '.')
    await until(() =>
      expect(service.server.requests(`GET /api/v1/captures/${datasetId(1)}/frames/1`)).toHaveLength(
        1,
      ),
    )
    press(viewer, '.')
    await until(() =>
      expect(m.find('.viewer img').getAttribute('src')).toContain('/frames/2/preview'),
    )
    release()
    await vi.advanceTimersByTimeAsync(0)
    await nextTick()
    expect(m.all('.viewer canvas')).toHaveLength(0)
    expect(m.find('.viewer img').getAttribute('src')).toContain('/frames/2/preview')
    expect(painted).toHaveLength(0)
  })

  it('goes through a dataset’s frames, and plays them', async () => {
    const service = new GalleryService([entry(1, { kind: 'burst', name: 'Burst 1', frames: 3 })])
    const m = view(service, service.datasets[0] as Entry)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    load(m)
    expect(m.find('.viewer .said').textContent).toBe('Frame 1 of 3')
    const slider = m.find<HTMLInputElement>('.viewer input[type="range"]')
    expect([slider.min, slider.max, slider.getAttribute('aria-valuetext')]).toEqual([
      '0',
      '2',
      'Frame 1 of 3',
    ])
    const viewer = m.find('.viewer')
    press(viewer, '.')
    await until(() => expect(m.find('.viewer .said').textContent).toBe('Frame 2 of 3'))
    await until(() =>
      expect(m.find('.viewer img').getAttribute('src')).toContain('/frames/1/preview'),
    )
    press(viewer, ',')
    await until(() => expect(m.find('.viewer .said').textContent).toBe('Frame 1 of 3'))
    press(viewer, ',')
    await nextTick()
    expect(m.find('.viewer .said').textContent).toBe('Frame 1 of 3')
    load(m)

    button(m, 'Play the frames').click()
    await until(() => expect(button(m, 'Pause')).toBeDefined())
    // Each frame shows for its seconds from when it is drawn.
    await vi.advanceTimersByTimeAsync(SECONDS * 1000)
    await until(() => expect(m.find('.viewer .said').textContent).toBe('Frame 2 of 3'))
    await vi.advanceTimersByTimeAsync(SECONDS * 1000)
    expect(m.find('.viewer .said').textContent).toBe('Frame 2 of 3')
    load(m)
    await vi.advanceTimersByTimeAsync(SECONDS * 1000)
    await until(() => expect(m.find('.viewer .said').textContent).toBe('Frame 3 of 3'))
    load(m)
    await vi.advanceTimersByTimeAsync(SECONDS * 1000)
    // At the end, it stops.
    await until(() => expect(button(m, 'Play the frames')).toBeDefined())
    expect(m.find('.viewer .said').textContent).toBe('Frame 3 of 3')
    // The frames were asked for once.
    expect(service.inputs('frames')).toHaveLength(1)
  })

  it('shows the picture an image viewer names', async () => {
    const service = new GalleryService([])
    const shown = entry(1, { viewer: { type: 'image', artifact: 'preview.jpg' } })
    const m = view(service, shown)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    expect(m.find('.viewer img').getAttribute('src')).toBe(
      `http://tetera.test/api/v1/captures/${datasetId(1)}/artifacts/preview.jpg`,
    )
    expect(m.find('.viewer img').getAttribute('alt')).toBe('Capture 1')
    expect(m.all('.viewer .said')).toHaveLength(0)
    load(m)
    await until(() => expect(status(m)).toEqual([]))
    expect(service.inputs('details')).toEqual([])
  })

  it('says deep zoom comes later', async () => {
    const shown = entry(1, { viewer: { type: 'deep_zoom', artifact: 'pyramid.dzi' } })
    const m = view(new GalleryService([]), shown)
    await until(() => expect(status(m)[0]).toContain('Deep zoom isn’t here yet'))
  })

  it('says what failed: the dataset unread, or a picture that doesn’t load', async () => {
    const service = new GalleryService([entry(1)])
    service.failing.set('details', 'no such dataset')
    const m = view(service, entry(1))
    await until(() => expect(status(m)).toEqual(['The frames can’t be shown: no such dataset']))
    expect(m.find('.viewer .message').getAttribute('role')).toBe('alert')
    m.unmount()
    mounted.splice(0)

    service.failing.delete('details')
    const other = view(service, entry(1))
    await until(() => expect(other.all('.viewer img')).toHaveLength(1))
    other.find('.viewer img').dispatchEvent(new Event('error'))
    await until(() =>
      expect(status(other)).toEqual(['Frame 1 can’t be shown: it couldn’t be loaded']),
    )
  })

  it('closes on Escape, or its button, and not on the keys of a field', async () => {
    const service = new GalleryService([entry(1, { kind: 'burst', frames: 2 })])
    const m = view(service, service.datasets[0] as Entry)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    const seconds = m.find<HTMLInputElement>('.viewer .foot input[role="spinbutton"]')
    press(seconds, 'Escape')
    press(seconds, '.')
    await nextTick()
    expect(m.emitted.close).toBeUndefined()
    expect(m.find('.viewer .said').textContent).toBe('Frame 1 of 2')
    press(m.find('.viewer'), 'Escape')
    expect(m.emitted.close).toHaveLength(1)
    button(m, 'Close the viewer').click()
    expect(m.emitted.close).toHaveLength(2)
  })
})

describe('on a microscope that asks for its token', () => {
  const SECRET = 's3cret'
  const preview = () => `/api/v1/captures/${datasetId(1)}/frames/0/preview`

  /** The service, asking for its token, which the browser has kept. */
  function guarded(): GalleryService {
    const service = new GalleryService([entry(1)])
    service.server.askForToken(SECRET)
    service.client.token.give(SECRET)
    return service
  }

  it('shows a picture fetched with the token, from an object URL', async () => {
    const service = guarded()
    service.server.routes.set(
      `GET ${preview()}`,
      () => new Response(new Blob(['a JPEG'], { type: 'image/jpeg' })),
    )
    const m = view(service, entry(1))
    await until(() => expect(m.find('.viewer img').getAttribute('src')).toMatch(/^blob:/))
    const asked = service.server.requests(`GET ${preview()}`)
    expect(asked.map((r) => r.headers.get('Authorization'))).toEqual([`Bearer ${SECRET}`])
    load(m)
    await until(() => expect(status(m)).toEqual([]))
  })

  it('says a picture it couldn’t fetch couldn’t be loaded', async () => {
    const m = view(guarded(), entry(1))
    await until(() => expect(status(m)).toEqual(['Frame 1 can’t be shown: it couldn’t be loaded']))
  })
})
