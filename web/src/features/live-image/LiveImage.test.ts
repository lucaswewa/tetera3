// The live image (P1.20), after microscope's `web/tests/unit/live/LiveImage.spec.ts`, against
// the fake service and its `preview` Thing: the MJPEG stream drawn, each frame counted, at its
// size, and named; its frame rate, falling once frames stop; why there is no image, and the image
// again once there is; the stream watched only while it is on screen, the page shown and the
// service connected; turned off by the preference; the WebSocket taken when there is one, its
// viewport asked for as the box changes, each frame acknowledged once drawn; a flash at the
// capture's event and when every live image flashes; and where it is double-clicked.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import {
  FIRST_RETRY,
  FRAMES_LINGER,
  HEARTBEAT,
  LINGER,
  LONGEST_CONTACT_RETRY,
  LONGEST_RETRY,
} from '../../api'
import { jpeg, problem } from '../../api/testing'
import { until } from '../../ui/testing'
import LiveImage from './LiveImage.vue'
import { FLASH_MS, flashLiveImages } from './flash'
import { PREFERENCES_KEY, useLiveImagePreferences } from './preferences'
import { RATE_WINDOW } from './rate'
import {
  BROKEN,
  Decoder,
  LiveService,
  Observers,
  Visibility,
  frameBytes,
  mountLive,
  previewThing,
  type MountedLive,
} from './testing'

let decoder: Decoder
let observers: Observers
let visibility: Visibility
const mounted: MountedLive[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  decoder = new Decoder()
  observers = new Observers()
  visibility = new Visibility()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  visibility.restore()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
})

function show(service: LiveService, props: Record<string, unknown> = {}): MountedLive {
  const m = mountLive(service, LiveImage, props)
  mounted.push(m)
  return m
}

const status = (m: MountedLive) => m.find('.live-image').dataset.status
const said = (m: MountedLive) => m.find('[role="status"]').textContent
const canvasOf = (m: MountedLive) => m.find<HTMLCanvasElement>('canvas')
const frames = (m: MountedLive) => canvasOf(m).dataset.frames

/** Promises' work done, as far as a frame's way to the canvas takes, without time going by. */
async function flush(): Promise<void> {
  for (let i = 0; i < 10; i += 1) await vi.advanceTimersByTimeAsync(0)
}

describe('the live image', () => {
  it('draws the preview’s MJPEG stream, each frame counted at its size, named for those who can’t see it', async () => {
    const service = new LiveService()
    const m = show(service)
    const canvas = canvasOf(m)
    expect(canvas.getAttribute('role')).toBe('img')
    expect(canvas.getAttribute('aria-label')).toBe('The live image')
    expect(said(m)).toBe('Connecting to the camera…')
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(m.find('.live-image').dataset.source).toBe('mjpeg')
    expect(service.watched('preview/lores_mjpeg_stream'), 'the full stream, unless told').toEqual(
      [],
    )
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    expect(status(m)).toBe('live')
    expect(m.all('.cover'), 'nothing over the image once it is live').toEqual([])
    expect([canvas.width, canvas.height]).toEqual([640, 480])
    decoder.size = { width: 320, height: 240 }
    service.stream().push(jpeg(2))
    await until(() => expect(frames(m)).toBe('2'))
    expect([canvas.width, canvas.height]).toEqual([320, 240])
    expect(decoder.made.map((bitmap) => bitmap.closed)).toEqual([true, true])
  })

  it('shows the stream it is told, of the Thing it is told, named as it is told', async () => {
    const service = new LiveService({ preview: previewThing(), 'camera.2': previewThing() })
    const m = show(service, {
      thing: 'camera.2',
      stream: 'lores_mjpeg_stream',
      label: 'The second camera',
    })
    await until(() => expect(service.watched('camera.2/lores_mjpeg_stream')).toHaveLength(1))
    expect(service.mjpeg()).toEqual([])
    expect(canvasOf(m).getAttribute('aria-label')).toBe('The second camera')
    service.stream('camera.2/lores_mjpeg_stream').push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
  })

  it('shows its frame rate, which falls to none once frames stop', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    for (let n = 1; n <= 10; n += 1) {
      service.stream().push(jpeg(n))
      await flush()
      expect(frames(m)).toBe(String(n))
      await vi.advanceTimersByTimeAsync(100)
    }
    const rate = m.find('.rate')
    expect(rate.textContent).toBe('Frame rate: 10 fps')
    expect(rate.querySelector('.visually-hidden')?.textContent).toBe('Frame rate: ')
    await vi.advanceTimersByTimeAsync(RATE_WINDOW)
    expect(m.find('.rate').textContent).toBe('Frame rate: 0 fps')
  })

  it('hides its frame rate when told', async () => {
    const service = new LiveService()
    const m = show(service, { showRate: false })
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    expect(m.all('.rate')).toEqual([])
  })

  it('lies fitted in its box, or filling it, as it is told', async () => {
    const m = show(new LiveService())
    expect(m.find('.live-image').classList.contains('fit')).toBe(true)
    m.props.fit = 'fill'
    await nextTick()
    expect(m.find('.live-image').classList.contains('fill')).toBe(true)
    expect(m.find('.live-image').classList.contains('fit')).toBe(false)
  })
})

describe('why there is no image', () => {
  it('is said while the service is away, its stream let go, and the image comes back with it', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    service.server.kill()
    await vi.advanceTimersByTimeAsync(HEARTBEAT)
    await until(() => expect(status(m)).toBe('offline'))
    expect(said(m)).toBe('No connection to the microscope.')
    // Let go, the stream isn't asked for again while the service is away, however long.
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    const asked = () => service.server.requests('GET /api/v1/preview/mjpeg_stream').length
    const before = asked()
    await vi.advanceTimersByTimeAsync(20_000)
    expect(asked()).toBe(before)
    expect(said(m)).toBe('No connection to the microscope.')
    service.server.revive()
    // Back once contact is made again, and the stream asked for again, each after its wait.
    await vi.advanceTimersByTimeAsync(LONGEST_CONTACT_RETRY + LONGEST_RETRY)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(2))
    await until(() => expect(frames(m)).toBe('2'))
    expect(status(m)).toBe('live')
  })

  it('is said when the microscope has no live image', async () => {
    const m = show(new LiveService({ camera: {} }))
    await until(() => expect(status(m)).toBe('none'))
    expect(said(m)).toBe('This microscope has no live image.')
    const other = show(new LiveService(), { stream: 'nothing' })
    await until(() => expect(status(other)).toBe('none'))
  })

  it('is said while its stream fails, until the stream comes', async () => {
    const service = new LiveService()
    let asked = 0
    service.server.routes.set('GET /api/v1/preview/mjpeg_stream', (request) => {
      asked += 1
      if (asked === 1) return problem(503, 'Service Unavailable', 'The camera is starting.')
      const stream = service.server.mjpegStream(request)
      stream.push(jpeg(1))
      return stream.response
    })
    const m = show(service)
    await until(() => expect(status(m)).toBe('error'))
    expect(said(m)).toBe('The live image isn’t available: The camera is starting.')
    await vi.advanceTimersByTimeAsync(FIRST_RETRY)
    await until(() => expect(frames(m)).toBe('1'))
    expect(status(m)).toBe('live')
  })

  it('is no frame at all while its frames don’t decode', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(BROKEN)
    await until(() => expect(decoder.refused).toBe(1))
    await flush()
    expect(frames(m)).toBeUndefined()
    expect(said(m)).toBe('Connecting to the camera…')
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
  })
})

describe('the stream watched', () => {
  it('only while the live image is on screen, and again once it is', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    observers.onScreen(false)
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    await until(() => expect(service.watched()).toEqual([]))
    observers.onScreen(true)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(2))
    await until(() => expect(frames(m)).toBe('2'))
    expect(service.mjpeg()).toHaveLength(2)
  })

  it('only while the page is shown, and again once it is', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    visibility.hide(true)
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    await until(() => expect(service.watched()).toEqual([]))
    visibility.hide(false)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
  })

  it('not at all from a page that starts hidden, until it is shown', async () => {
    visibility.hide(true)
    const service = new LiveService()
    const m = show(service)
    await until(() =>
      expect(service.server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1),
    )
    await flush()
    expect(service.mjpeg()).toEqual([])
    visibility.hide(false)
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(status(m)).toBe('connecting')
  })

  it('no longer once it is gone, and its observers with it', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(observers.observing).toBe(2)
    mounted.splice(mounted.indexOf(m), 1)
    m.unmount()
    expect(observers.observing).toBe(0)
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    await until(() => expect(service.watched()).toEqual([]))
  })
})

describe('the stream turned off', () => {
  it('asks for nothing, says so, and is turned on again from where it says so', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    useLiveImagePreferences().streamOff = true
    await until(() => expect(status(m)).toBe('off'))
    expect(said(m)).toBe('The live image is turned off.')
    expect(canvasOf(m).style.display, 'the last frame isn’t left showing').toBe('none')
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    await until(() => expect(service.watched()).toEqual([]))
    const on = m.find<HTMLButtonElement>('.cover button')
    expect(on.textContent?.trim()).toBe('Turn it on')
    on.click()
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? 'null')).toEqual({
      streamOff: false,
      fit: 'fit',
    })
    service.stream().push(jpeg(2))
    await until(() => expect(frames(m)).toBe('2'))
    expect(canvasOf(m).style.display).toBe('')
  })

  it('asks for nothing from the start when this browser kept it off', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ streamOff: true, fit: 'fit' }))
    const service = new LiveService()
    const m = show(service)
    expect(status(m)).toBe('off')
    await until(() =>
      expect(service.server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1),
    )
    await flush()
    expect(service.mjpeg()).toEqual([])
    expect(service.followed(), 'nor the capture’s event').toBe(false)
  })
})

describe('the WebSocket', () => {
  const withSocket = () => new LiveService({ preview: previewThing({ sockets: ['stream'] }) })

  it('is taken when the preview has one: its viewport asked for, each frame acknowledged once drawn', async () => {
    const service = withSocket()
    const m = show(service)
    await until(() => expect(service.sockets).toHaveLength(1))
    expect(service.sockets[0]!.url).toBe('ws://tetera.test/api/v1/preview/stream')
    expect(m.find('.live-image').dataset.source).toBe('socket')
    expect(service.mjpeg(), 'no MJPEG stream as well').toEqual([])
    observers.resize(1000, 700)
    await nextTick()
    service.sockets[0]!.open()
    expect(LiveService.said(service.sockets[0]!)).toEqual([
      { width: 1024, height: 704, max_rate: 30 },
    ])
    service.sockets[0]!.message(frameBytes({ sequence: 41 }))
    await until(() => expect(frames(m)).toBe('1'))
    expect(LiveService.said(service.sockets[0]!).at(-1)).toEqual({
      width: 1024,
      height: 704,
      max_rate: 30,
      ack: 41,
    })
    expect(status(m)).toBe('live')
    expect([canvasOf(m).width, canvasOf(m).height]).toEqual([640, 480])
  })

  it('asks for the viewport again as the box changes, at the screen’s pixels, and filled', async () => {
    vi.stubGlobal('devicePixelRatio', 2)
    const service = withSocket()
    const m = show(service)
    await until(() => expect(service.sockets).toHaveLength(1))
    service.sockets[0]!.open()
    observers.resize(1000, 700)
    await until(() =>
      expect(LiveService.said(service.sockets[0]!).at(-1)).toEqual({
        width: 2016,
        height: 1408,
        max_rate: 30,
      }),
    )
    service.sockets[0]!.message(frameBytes({ sequence: 1 }))
    await until(() => expect(frames(m)).toBe('1'))
    // 640 × 480, filling 1000 × 700: 1000 × 750, at 2 device pixels to each.
    m.props.fit = 'fill'
    await until(() =>
      expect(LiveService.said(service.sockets[0]!).at(-1)).toEqual({
        width: 2016,
        height: 1504,
        max_rate: 30,
        ack: 1,
      }),
    )
  })

  it('is closed when the stream is turned off, and opened again when it is turned on', async () => {
    const service = withSocket()
    const m = show(service)
    await until(() => expect(service.sockets).toHaveLength(1))
    service.sockets[0]!.open()
    useLiveImagePreferences().streamOff = true
    await until(() => expect(service.sockets[0]!.closed?.code).toBe(1000))
    expect(status(m)).toBe('off')
    useLiveImagePreferences().streamOff = false
    await until(() => expect(service.openSockets).toHaveLength(1))
    expect(service.sockets).toHaveLength(2)
  })

  it('says why when what it is sent isn’t a frame', async () => {
    const service = withSocket()
    const m = show(service)
    await until(() => expect(service.sockets).toHaveLength(1))
    service.sockets[0]!.open()
    service.sockets[0]!.message(new ArrayBuffer(10))
    await until(() => expect(status(m)).toBe('error'))
    expect(said(m)).toBe(
      'The live image isn’t available: a message of 10 bytes is shorter than a header.',
    )
  })

  it('isn’t taken when the live image is told to show MJPEG', async () => {
    const service = withSocket()
    const m = show(service, { source: 'mjpeg' })
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(service.sockets).toEqual([])
    expect(m.find('.live-image').dataset.source).toBe('mjpeg')
  })
})

describe('the flash', () => {
  it('comes at the capture’s event, and goes once it is over', async () => {
    const service = new LiveService()
    const m = show(service)
    await until(() => expect(service.followed()).toBe(true))
    expect(m.all('[data-flash]')).toEqual([])
    service.send('captured', { id: 'capture-1' })
    await until(() => expect(m.all('[data-flash]')).toHaveLength(1))
    expect(m.find('[data-flash]').getAttribute('aria-hidden')).toBe('true')
    await vi.advanceTimersByTimeAsync(FLASH_MS)
    await until(() => expect(m.all('[data-flash]')).toEqual([]))
  })

  it('comes when every live image is flashed, each flash a new one', async () => {
    const service = new LiveService()
    const m = show(service)
    const other = show(service)
    flashLiveImages()
    await nextTick()
    expect(m.all('[data-flash]'), 'one in each').toHaveLength(2)
    const first = m.find('[data-flash]')
    flashLiveImages()
    await nextTick()
    expect(m.all('[data-flash]')).toHaveLength(2)
    expect(m.find('[data-flash]'), 'a new element, its fade begun again').not.toBe(first)
    expect(other.root.querySelectorAll('[data-flash]')).toHaveLength(1)
  })

  it('follows the event it is told, or none', async () => {
    const service = new LiveService({ preview: previewThing({ events: ['captured', 'snapped'] }) })
    const told = show(service, { flashOn: { thing: 'preview', event: 'snapped' } })
    await until(() => expect(service.followed()).toBe(true))
    service.send('captured')
    await flush()
    expect(told.all('[data-flash]')).toEqual([])
    service.send('snapped')
    await until(() => expect(told.all('[data-flash]')).toHaveLength(1))
    mounted.splice(0).forEach((m) => m.unmount())

    const quiet = new LiveService()
    show(quiet, { flashOn: null })
    await until(() => expect(quiet.watched()).toHaveLength(1))
    await flush()
    expect(quiet.followed()).toBe(false)
  })

  it('isn’t followed while the stream is turned off', async () => {
    const service = new LiveService()
    show(service)
    await until(() => expect(service.followed()).toBe(true))
    useLiveImagePreferences().streamOff = true
    // The events' stream stops `LINGER` after its last follower has left: on the clock, not
    // on `until`'s tries, which move it a few milliseconds each.
    await vi.advanceTimersByTimeAsync(LINGER)
    await until(() => expect(service.followed()).toBe(false))
  })
})

describe('a double-click on the image', () => {
  it('says where it falls on the image, from its centre, once it has one', async () => {
    const service = new LiveService()
    const m = show(service)
    const canvas = canvasOf(m)
    vi.spyOn(canvas, 'getBoundingClientRect').mockReturnValue({
      left: 10,
      top: 20,
      width: 1000,
      height: 1000,
    } as DOMRect)
    // 640 × 480 frames are drawn 1000 × 750 here: 125 px of letterboxing above.
    const at = (x: number, y: number) =>
      canvas.dispatchEvent(new MouseEvent('dblclick', { clientX: x, clientY: y, bubbles: true }))
    at(760, 520)
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(frames(m)).toBe('1'))
    at(760, 520)
    at(760, 140)
    expect(m.emitted.doubleClick).toEqual([[{ x: 0.25, y: 0 }]])
  })
})
