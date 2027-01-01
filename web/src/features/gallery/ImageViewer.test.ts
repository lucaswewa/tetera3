// The Gallery's viewer (P1.27), after microscope's test of its image viewer: a frame's preview, or
// its raw pixels drawn where it has none; zoomed and panned by its buttons, its keys and the
// pointer; a dataset's frames gone through and played; a picture an image viewer names; what
// failed, said; Escape, or its button, closing it; and on a microscope that asks for its token,
// the picture fetched with it (P2.22, ADR-0033). Since P4.09: a deep-zoom picture, over
// OpenSeadragon by hand, with the same buttons and keys; the looks of every picture, and their
// reset; full screen; a sequence frame's time; and the next two frames fetched ahead.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { ROOT, problem } from '../../api/testing'
import { press, until } from '../../ui/testing'
import { Observers } from '../live-image/testing'
import { dzi, fake, type FakeViewer } from '../viewer/testing'
import type { Entry } from './cards'
import ImageViewer from './ImageViewer.vue'
import { SECONDS } from './playback'
import { GalleryService, datasetId, entry, mountGallery, type MountedGallery } from './testing'

vi.mock('openseadragon', async () => (await import('../viewer/testing')).library())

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
    // One frame: nothing to play, and no frame to choose.
    expect(m.all('.viewer input[aria-label="Frame"]')).toHaveLength(0)
    expect(m.all('.viewer button[aria-label="Play the frames"]')).toHaveLength(0)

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
    const raw = (index: number) =>
      service.server.requests(`GET /api/v1/captures/${datasetId(1)}/frames/${index}`)
    // The next two, fetched ahead.
    await until(() => expect([raw(1), raw(2)].map((asked) => asked.length)).toEqual([1, 1]))
    // Frame 2's pixels are slow to come; frame 3's come at once.
    const release = service.hold('raw/1')
    press(viewer, '.')
    await until(() => expect(raw(1)).toHaveLength(2))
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

/** A looks' slider, by its label. */
function look(m: MountedGallery, label: string): HTMLInputElement {
  const named = m.all<HTMLLabelElement>('.viewer .look label').find((e) => e.textContent === label)
  const slider = document.getElementById(named?.htmlFor ?? '')
  if (!(slider instanceof HTMLInputElement)) throw new Error(`no slider is labelled ${label}`)
  return slider
}

/** `slider` moved to `value`, as the browser moves it. */
function move(slider: HTMLInputElement, value: number): void {
  slider.value = String(value)
  slider.dispatchEvent(new Event('input'))
}

/** The button whose text is `text`. */
function textButton(m: MountedGallery, text: string): HTMLButtonElement {
  const found = m
    .all<HTMLButtonElement>('.viewer button')
    .find((b) => b.textContent?.trim() === text)
  if (found === undefined) throw new Error(`no button says ${text}`)
  return found
}

describe('a picture’s looks', () => {
  it('change the picture on the screen alone, each from 0 to 200 %, and are reset', async () => {
    const service = new GalleryService([entry(1, { kind: 'burst', frames: 2 })])
    const m = view(service, service.datasets[0] as Entry)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    observers.resize(800, 600)
    load(m)
    await until(() => expect(status(m)).toEqual([]))
    const image = () => m.find<HTMLImageElement>('.viewer img')
    // As it is, the picture is drawn with no filter at all.
    expect(image().style.filter).toBe('none')
    const group = m.find('.viewer [role="group"]')
    expect(document.getElementById(group.getAttribute('aria-labelledby') ?? '')?.textContent).toBe(
      'Looks',
    )
    const [brightness, contrast, saturation] = ['Brightness', 'Contrast', 'Saturation'].map(
      (label) => look(m, label),
    )
    if (brightness === undefined || contrast === undefined || saturation === undefined) {
      throw new Error('a look is missing')
    }
    expect(
      [brightness, contrast, saturation].map((slider) => [
        slider.min,
        slider.max,
        slider.value,
        slider.getAttribute('aria-valuetext'),
      ]),
    ).toEqual([
      ['0', '200', '100', '100%'],
      ['0', '200', '100', '100%'],
      ['0', '200', '100', '100%'],
    ])
    const reset = textButton(m, 'Reset the looks')
    expect(reset.disabled).toBe(true)
    const asked = service.server.received.length

    move(brightness, 150)
    move(saturation, 0)
    await until(() =>
      expect(image().style.filter).toBe('brightness(150%) contrast(100%) saturate(0%)'),
    )
    expect(brightness.getAttribute('aria-valuetext')).toBe('150%')
    expect(reset.disabled).toBe(false)
    // On the screen alone: nothing was asked of the service for them.
    expect(service.server.received).toHaveLength(asked)
    // A slider's arrows are its own: the picture isn't moved.
    const before = layer(m)
    press(contrast, 'ArrowRight')
    await nextTick()
    expect(layer(m)).toBe(before)
    // The next frame keeps them.
    press(m.find('.viewer'), '.')
    await until(() => expect(image().getAttribute('src')).toContain('/frames/1/preview'))
    expect(image().style.filter).toBe('brightness(150%) contrast(100%) saturate(0%)')

    reset.click()
    await until(() => expect(image().style.filter).toBe('none'))
    expect([brightness, contrast, saturation].map((slider) => slider.value)).toEqual([
      '100',
      '100',
      '100',
    ])
    expect(reset.disabled).toBe(true)
  })

  it('change a frame drawn from its raw pixels too', async () => {
    const service = new GalleryService([entry(1)])
    service.previews.set(datasetId(1), () => false)
    const m = view(service, entry(1))
    await until(() => expect(painted).toHaveLength(1))
    const canvas = () => m.find<HTMLCanvasElement>('.viewer canvas')
    expect(canvas().style.filter).toBe('none')
    move(look(m, 'Contrast'), 200)
    await until(() =>
      expect(canvas().style.filter).toBe('brightness(100%) contrast(200%) saturate(100%)'),
    )
  })
})

describe('full screen', () => {
  /** Where the browser can fill the screen: as it does, by hand; undone after the test. */
  function fillable() {
    let shown: Element | null = null
    const change = (to: Element | null) => {
      shown = to
      document.dispatchEvent(new Event('fullscreenchange'))
    }
    const defined = [
      [document, 'fullscreenEnabled', { configurable: true, value: true }],
      [document, 'fullscreenElement', { configurable: true, get: () => shown }],
      [
        document,
        'exitFullscreen',
        { configurable: true, value: () => Promise.resolve(change(null)) },
      ],
      [
        HTMLElement.prototype,
        'requestFullscreen',
        {
          configurable: true,
          value(this: HTMLElement) {
            change(this)
            return Promise.resolve()
          },
        },
      ],
    ] as const
    const before = defined.map(
      ([owner, name]) => [owner, name, Object.getOwnPropertyDescriptor(owner, name)] as const,
    )
    for (const [owner, name, property] of defined) Object.defineProperty(owner, name, property)
    undo.push(() => {
      for (const [owner, name, property] of before) {
        if (property === undefined) Reflect.deleteProperty(owner, name)
        else Object.defineProperty(owner, name, property)
      }
    })
    return {
      shown: () => shown,
      /** The browser leaves full screen itself, as on its own Escape. */
      left: () => change(null),
    }
  }

  const undo: (() => void)[] = []
  afterEach(() => {
    for (const one of undo.splice(0)) one()
  })

  it('isn’t offered where the browser can’t fill the screen', async () => {
    const m = view(new GalleryService([entry(1)]), entry(1))
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    expect(m.all('.viewer button[aria-label="Full screen"]')).toHaveLength(0)
    press(m.find('.viewer'), 'f')
    press(m.find('.viewer'), 'Escape')
    expect(m.emitted.close).toHaveLength(1)
  })

  it('fills the screen with the viewer by its button or f, and Escape leaves it first', async () => {
    const screen = fillable()
    const m = view(new GalleryService([entry(1)]), entry(1))
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    const viewer = m.find('.viewer')
    button(m, 'Full screen').click()
    await until(() => expect(screen.shown()).toBe(viewer))
    await until(() => expect(button(m, 'Leave full screen')).toBeDefined())
    // Escape leaves full screen, and the viewer stays.
    press(viewer, 'Escape')
    await until(() => expect(screen.shown()).toBeNull())
    expect(m.emitted.close).toBeUndefined()
    press(viewer, 'f')
    await until(() => expect(screen.shown()).toBe(viewer))
    press(viewer, 'F')
    await until(() => expect(screen.shown()).toBeNull())
    button(m, 'Full screen').click()
    await until(() => expect(screen.shown()).toBe(viewer))
    // The browser left it itself: the next Escape closes the viewer.
    screen.left()
    await until(() => expect(button(m, 'Full screen')).toBeDefined())
    press(viewer, 'Escape')
    expect(m.emitted.close).toHaveLength(1)
    // Closed as it fills the screen, it leaves it.
    press(viewer, 'f')
    await until(() => expect(screen.shown()).toBe(viewer))
    m.unmount()
    mounted.splice(0)
    expect(screen.shown()).toBeNull()
  })
})

describe('a sequence', () => {
  it('says when each frame was taken, from its record', async () => {
    const shown = entry(1, { kind: 'sequence', name: 'Timelapse 1', frames: 3 })
    const service = new GalleryService([shown])
    service.records.set(datasetId(1), (index) => ({
      place: { point: { index, elapsed: index * 10_000 + 213 } },
    }))
    const m = view(service, shown)
    const said = () => m.find('.viewer .said').textContent
    await until(() => expect(said()).toBe('Frame 1 of 3, at 0:00:00.2'))
    const slider = m.find<HTMLInputElement>('.viewer input[aria-label="Frame"]')
    expect(slider.getAttribute('aria-valuetext')).toBe('Frame 1 of 3, at 0:00:00.2')
    load(m)
    press(m.find('.viewer'), '.')
    await until(() => expect(said()).toBe('Frame 2 of 3, at 0:00:10.2'))
    move(slider, 2)
    await until(() => expect(said()).toBe('Frame 3 of 3, at 0:00:20.2'))
    // A frame whose record says no time: its number alone.
    service.records.set(datasetId(1), () => ({ place: { burst: 0 } }))
    m.unmount()
    mounted.splice(0)
    const other = view(service, shown)
    await until(() => expect(other.find('.viewer .said').textContent).toBe('Frame 1 of 3'))
  })

  it('fetches the next two frames ahead as each is shown, and lets them go as it closes', async () => {
    const shown = entry(1, { kind: 'sequence', frames: 5 })
    const service = new GalleryService([shown])
    const preview = (index: number) =>
      service.server.requests(`GET /api/v1/captures/${datasetId(1)}/frames/${index}/preview`)
    // Their answers held: the page's fetch gives up as its signal aborts.
    for (const index of [1, 2, 3, 4]) {
      service.server.routes.set(
        `GET /api/v1/captures/${datasetId(1)}/frames/${index}/preview`,
        () => new Promise<Response>(() => {}),
      )
    }
    const m = view(service, shown)
    await until(() => expect(m.all('.viewer img')).toHaveLength(1))
    // Not before the frame shown has come.
    await vi.advanceTimersByTimeAsync(0)
    expect(preview(1)).toHaveLength(0)
    load(m)
    await until(() => expect([1, 2, 3].map((n) => preview(n).length)).toEqual([1, 1, 0]))
    expect(preview(1)[0]?.headers.get('Accept')).toBe('image/*')
    press(m.find('.viewer'), '.')
    await until(() =>
      expect(m.find('.viewer img').getAttribute('src')).toContain('/frames/1/preview'),
    )
    load(m)
    await until(() => expect([1, 2, 3, 4].map((n) => preview(n).length)).toEqual([1, 1, 1, 0]))
    // The frame now shown is no longer wanted ahead; the two after it are.
    expect([1, 2, 3].map((n) => preview(n)[0]?.signal?.aborted)).toEqual([true, false, false])
    m.unmount()
    mounted.splice(0)
    expect([2, 3].map((n) => preview(n)[0]?.signal?.aborted)).toEqual([true, true])
  })
})

describe('a deep-zoom picture', () => {
  const DESCRIPTOR = `/api/v1/captures/${datasetId(1)}/artifacts/mosaic.dzi`
  const TILE = `/api/v1/captures/${datasetId(1)}/artifacts/mosaic_files/12/0_0.jpeg`
  const stitched = () =>
    entry(1, {
      kind: 'result',
      cardType: 'tetera.stitched',
      name: 'Kidney scan',
      viewer: { type: 'deep_zoom', artifact: 'mosaic.dzi' },
    })

  beforeEach(() => {
    fake.viewers.length = 0
  })

  /** The viewer of a stitched image, its descriptor answered by `answer`; and its deep zoom's. */
  async function opened(
    service = new GalleryService([]),
    answer: () => Response = () => new Response(dzi(3000, 2000)),
  ) {
    service.server.routes.set(`GET ${DESCRIPTOR}`, answer)
    service.server.routes.set(
      `GET ${TILE}`,
      () => new Response(new Blob(['a JPEG'], { type: 'image/jpeg' })),
    )
    const m = view(service, stitched())
    await until(() => expect(fake.viewers).toHaveLength(1))
    return { service, m, deep: fake.viewers[0] as FakeViewer }
  }

  it('opens from the descriptor at its card’s link, said to load until its first view has come', async () => {
    const { service, m, deep } = await opened()
    expect(status(m)).toEqual(['Loading…'])
    await until(() => expect(deep.added).toHaveLength(1))
    expect(service.server.requests(`GET ${DESCRIPTOR}`)).toHaveLength(1)
    const picture = m.find('.viewer .deep')
    expect(picture.getAttribute('role')).toBe('img')
    expect(picture.getAttribute('aria-label')).toBe('Kidney scan, in deep zoom')
    expect(picture.getAttribute('aria-busy')).toBe('true')
    const item = deep.add()
    item.raise('fully-loaded-change', { fullyLoaded: true })
    await until(() => expect(status(m)).toEqual([]))
    expect(picture.getAttribute('aria-busy')).toBe('false')
    expect(m.find('.viewer .scale').textContent).toBe('200%')
    // No frames: none said, none to play; its looks alone.
    expect(m.all('.viewer .said')).toHaveLength(0)
    expect(m.all('.viewer input[aria-label="Frame"]')).toHaveLength(0)
    expect(m.all('.viewer .look input[type="range"]')).toHaveLength(3)
    expect(service.inputs('details')).toEqual([])
    expect(service.inputs('frames')).toEqual([])
    // A tile, through the app's client.
    const { ended } = deep.download(12, 0, 0)
    await until(() => expect(ended).toEqual([['finished', 'rasterBlob', true]]))
    expect(service.server.requests(`GET ${TILE}`)).toHaveLength(1)
  })

  it('is zoomed, panned and shown whole by the viewer’s buttons and keys', async () => {
    const { m, deep } = await opened()
    await until(() => expect(deep.added).toHaveLength(1))
    deep.add()
    const viewer = m.find('.viewer')
    button(m, 'Zoom in').click()
    button(m, 'Zoom out').click()
    press(viewer, '+')
    press(viewer, '-')
    // The picture moved left, and down: the view right, and up.
    press(viewer, 'ArrowRight')
    press(viewer, 'ArrowUp')
    press(viewer, '0')
    button(m, 'Show all of it').click()
    expect(deep.calls.filter(([call]) => call !== 'constrained')).toEqual([
      ['zoomBy', 1.5],
      ['zoomBy', 1 / 1.5],
      ['zoomBy', 1.5],
      ['zoomBy', 1 / 1.5],
      ['panBy', 0.48, 0],
      ['panBy', 0, -0.48],
      ['home'],
      ['home'],
    ])
    // Escape closes it, and its viewer is let go.
    press(viewer, 'Escape')
    expect(m.emitted.close).toHaveLength(1)
    m.unmount()
    mounted.splice(0)
    expect(deep.destroyed).toBe(true)
  })

  it('draws its picture in its looks', async () => {
    const { m } = await opened()
    const pictures = () => m.find('.viewer .pictures').style.getPropertyValue('--looks')
    await until(() => expect(pictures()).toBe('none'))
    move(look(m, 'Brightness'), 40)
    await until(() => expect(pictures()).toBe('brightness(40%) contrast(100%) saturate(100%)'))
    textButton(m, 'Reset the looks').click()
    await until(() => expect(pictures()).toBe('none'))
  })

  it('says a picture it can’t have', async () => {
    const { m } = await opened(new GalleryService([]), () =>
      problem(404, 'Not Found', 'no such artifact'),
    )
    await until(() => expect(status(m)).toEqual(['The picture can’t be shown: no such artifact']))
    expect(m.find('.viewer .message').getAttribute('role')).toBe('alert')
  })

  it('says a card whose link is missing has nothing to show', async () => {
    const service = new GalleryService([])
    const shown = stitched()
    const m = view(service, { ...shown, links: { ...shown.links, viewer: null } })
    await until(() =>
      expect(status(m)).toEqual(['The picture can’t be shown: the dataset has none']),
    )
    expect(fake.viewers).toEqual([])
  })

  it('on a microscope that asks for its token, fetches its descriptor and tiles with it', async () => {
    const SECRET = 's3cret'
    const service = new GalleryService([])
    service.server.askForToken(SECRET)
    service.client.token.give(SECRET)
    const { deep } = await opened(service)
    await until(() => expect(deep.added).toHaveLength(1))
    deep.add()
    const { ended } = deep.download(12, 0, 0)
    await until(() => expect(ended).toEqual([['finished', 'rasterBlob', true]]))
    const given = [DESCRIPTOR, TILE].map((path) =>
      service.server.requests(`GET ${path}`).map((r) => r.headers.get('Authorization')),
    )
    expect(given).toEqual([[`Bearer ${SECRET}`], [`Bearer ${SECRET}`]])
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
