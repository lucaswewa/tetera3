// The deep-zoom picture (P4.09), over OpenSeadragon by hand: opened in its box through the app's
// client, busy until shown, then its scale and whether it is sharp said; what couldn't be had,
// said whole; zoomed, panned and shown whole as the Gallery's viewer asks, as it asks P1.27's
// ZoomPan; its looks on the picture alone; another picture in its place, each let go; and still
// for one who asks for less motion.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, reactive, shallowRef } from 'vue'
import { Client, provideClient } from '../../api'
import { ROOT, problem } from '../../api/testing'
import { until } from '../../ui/testing'
import DeepZoom from './DeepZoom.vue'
import { dzi, fake, lastViewer } from './testing'

vi.mock('openseadragon', async () => (await import('./testing')).library())

const AT = `${ROOT}captures/abc/artifacts/mosaic.dzi`
const OTHER = `${ROOT}captures/def/artifacts/mosaic.dzi`
const TILES = '/api/v1/captures/abc/artifacts/mosaic_files/'

/** What the deep-zoom picture exposes to the viewer. */
interface Exposed {
  fit(): void
  zoomIn(): void
  zoomOut(): void
  pan(dx: number, dy: number): void
  readonly view: { readonly scale: number }
}

const unmounts: (() => void)[] = []

/** The picture, mounted with a client whose service refuses what `refusing` names. */
function mounted(props: Record<string, unknown> = {}, refused: readonly string[] = []) {
  const refusing = new Set<string>(refused)
  const asked: string[] = []
  const fetch: typeof globalThis.fetch = (input) => {
    const path = new URL(String(input)).pathname
    asked.push(path)
    if (refusing.has(path))
      return Promise.resolve(
        problem(404, 'Not Found', `no such ${path.endsWith('.dzi') ? 'artifact' : 'tile'}`),
      )
    if (path.endsWith('.dzi')) return Promise.resolve(new Response(dzi(3000, 2000)))
    return Promise.resolve(new Response(new Blob(['a JPEG'], { type: 'image/jpeg' })))
  }
  const state = reactive({ src: AT, label: 'Kidney scan, in deep zoom', filter: 'none', ...props })
  const emitted = { shown: [] as unknown[], failed: [] as string[] }
  const exposed = shallowRef<Exposed>()
  const Host = defineComponent(
    () => () =>
      h(DeepZoom, {
        ...state,
        ref: (instance: unknown) =>
          (exposed.value = (instance ?? undefined) as Exposed | undefined),
        onShown: (size: unknown) => emitted.shown.push(size),
        onFailed: (said: string) => emitted.failed.push(said),
      }),
  )
  const root = document.createElement('div')
  document.body.append(root)
  const app = createApp(Host)
  provideClient(app, new Client({ root: ROOT, fetch }))
  app.mount(root)
  const unmount = () => {
    app.unmount()
    root.remove()
  }
  unmounts.push(unmount)
  const box = () => {
    const found = document.querySelector<HTMLElement>('.deep')
    if (found === null) throw new Error('no picture is shown')
    return found
  }
  return { state, emitted, exposed, refusing, asked, box, unmount }
}

beforeEach(() => {
  fake.viewers.length = 0
})
afterEach(() => {
  for (const unmount of unmounts.splice(0)) unmount()
  vi.unstubAllGlobals()
  document.body.innerHTML = ''
})

describe('the deep-zoom picture', () => {
  it('opens in its box, busy until shown, then says its scale and whether it is sharp', async () => {
    const { emitted, box } = mounted()
    expect(box().getAttribute('role')).toBe('img')
    expect(box().getAttribute('aria-label')).toBe('Kidney scan, in deep zoom')
    expect(box().getAttribute('aria-busy')).toBe('true')
    const viewer = lastViewer()
    expect(viewer.options.element).toBe(box().querySelector('.pictures'))
    await until(() => expect(viewer.added).toHaveLength(1))
    const item = viewer.add()
    item.raise('fully-loaded-change', { fullyLoaded: true })
    await until(() => expect(box().getAttribute('aria-busy')).toBe('false'))
    expect(emitted.shown).toEqual([{ width: 3000, height: 2000 }])
    expect(box().dataset.sharp).toBe('true')
    expect(box().dataset.scale).toBe('2')
    item.raise('fully-loaded-change', { fullyLoaded: false })
    await until(() => expect(box().dataset.sharp).toBe('false'))
  })

  it('says what couldn’t be had, the picture or a part of it, in a sentence of its own', async () => {
    const refused = mounted({}, ['/api/v1/captures/abc/artifacts/mosaic.dzi'])
    await until(() =>
      expect(refused.emitted.failed).toEqual(['The picture can’t be shown: no such artifact']),
    )
    expect(refused.emitted.shown).toEqual([undefined])
    await until(() => expect(refused.box().getAttribute('aria-busy')).toBe('false'))
    refused.unmount()

    const shown = mounted()
    const viewer = lastViewer()
    await until(() => expect(viewer.added).toHaveLength(1))
    viewer.add().raise('fully-loaded-change', { fullyLoaded: true })
    shown.refusing.add(`${TILES}12/0_0.jpeg`)
    viewer.download(12, 0, 0)
    await until(() =>
      expect(shown.emitted.failed).toEqual(['A part of the picture can’t be shown: no such tile']),
    )
  })

  it('is zoomed, panned and shown whole as the viewer asks, as P1.27’s ZoomPan is', async () => {
    const { exposed } = mounted()
    const viewer = lastViewer()
    await until(() => expect(viewer.added).toHaveLength(1))
    viewer.add()
    exposed.value?.zoomIn()
    exposed.value?.zoomOut()
    exposed.value?.pan(48, 0)
    exposed.value?.fit()
    expect(viewer.calls).toEqual([
      ['zoomBy', 1.5],
      ['constrained'],
      ['zoomBy', 1 / 1.5],
      ['constrained'],
      ['panBy', -0.48, 0],
      ['constrained'],
      ['home'],
    ])
    expect(exposed.value?.view.scale).toBe(1)
  })

  it('draws its picture in its looks, and its navigator as it is', async () => {
    const { state, box } = mounted({ filter: 'brightness(120%) contrast(100%) saturate(50%)' })
    const pictures = () => box().querySelector<HTMLElement>('.pictures')
    expect(pictures()?.style.getPropertyValue('--looks')).toBe(
      'brightness(120%) contrast(100%) saturate(50%)',
    )
    state.filter = 'none'
    await nextTick()
    expect(pictures()?.style.getPropertyValue('--looks')).toBe('none')
  })

  it('opens another picture in its place, letting each go, the last as it is taken away', async () => {
    const { state, asked, unmount } = mounted()
    const first = lastViewer()
    await until(() => expect(first.added).toHaveLength(1))
    state.src = OTHER
    await until(() => expect(fake.viewers).toHaveLength(2))
    expect(first.destroyed).toBe(true)
    await until(() => expect(asked.at(-1)).toBe('/api/v1/captures/def/artifacts/mosaic.dzi'))
    const second = lastViewer()
    unmount()
    expect(second.destroyed).toBe(true)
  })

  it('doesn’t animate for one who asks for less motion', () => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: query === '(prefers-reduced-motion: reduce)',
    }))
    mounted()
    expect(lastViewer().options.animationTime).toBe(0)
  })
})
