// Panels drawn (ADR-0011), against the fake service: each of `tetera-ui-api`'s examples, every
// element of it drawn while its condition holds; conditions kept up as their properties change;
// a kind this app doesn't know, as a note; groups, titled, in rows and folding; rich text and
// its links; a progress bar, a value and a small live stream; and a Thing's own panel, read
// when it is drawn and when a button asks, with a notice when there is none to draw.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FRAMES_LINGER } from '../api'
import type { DataSchema } from '../api/td'
import { jpeg } from '../api/testing'
import { until } from '../ui/testing'
import PanelView from './PanelView.vue'
import ThingPanel from './ThingPanel.vue'
import { holds, reads } from './condition'
import { Service, mountWith, type Mounted, type ServedThing } from './testing'
import { SETTINGS_UI, isKnown, thingOf, type Element, type Panel } from './types'

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
})
const mounted: Mounted[] = []
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function show(service: Service, panel: Panel, own = 'camera'): Mounted {
  const m = mountWith(service, PanelView, { panel, own })
  mounted.push(m)
  return m
}

const examples = import.meta.glob<Panel>('../../../crates/tetera-ui-api/schema/examples/*.json', {
  eager: true,
  import: 'default',
})

/** Each element of `elements`, and of their groups, in order. */
function each(elements: readonly Element[]): Element[] {
  return elements.flatMap((e) => [e, ...(e.kind === 'group' ? each(e.elements as Element[]) : [])])
}

/** What a panel binds to, served: each property, action and stream it names, on its Thing. */
function served(panel: Panel, own: string): Record<string, ServedThing> {
  interface Serving {
    properties: Record<string, DataSchema>
    actions: Record<string, object>
    streams: string[]
  }
  const things: Record<string, Serving> = {}
  const thing = (name: string) => (things[name] ??= { properties: {}, actions: {}, streams: [] })
  const TYPES: Record<string, DataSchema> = {
    number: { type: 'number' },
    integer: { type: 'integer' },
    text: { type: 'string' },
    toggle: { type: 'boolean' },
    slider: { type: 'number' },
    progress: { type: 'number' },
  }
  for (const element of each(panel.elements)) {
    const { thing: named, property, action, camera } = element as Record<string, unknown>
    const at = thingOf(typeof named === 'string' ? named : undefined, own)
    if (typeof property === 'string') thing(at).properties[property] = TYPES[element.kind] ?? {}
    if (typeof action === 'string') thing(at).actions[action] = {}
    if (element.kind === 'stream') {
      const name = thingOf(typeof camera === 'string' ? camera : undefined, 'camera')
      thing(name).streams.push('lores_mjpeg_stream')
    }
    for (const read of element.when ? reads(element.when) : []) {
      thing(thingOf(read.thing, own)).properties[read.property] ??= {}
    }
  }
  return things
}

/** How many of `elements` are drawn while no value is known: those whose conditions hold so,
 * and within a group drawn, what it shows: a fold closed at first shows nothing. */
function drawnWhenUnknown(elements: readonly Element[]): number {
  return elements.reduce((count, e) => {
    if (e.when && !holds(e.when, () => null)) return count
    if (e.kind !== 'group') return count + 1
    const closed = e.fold === 'closed' && (e.title ?? '') !== ''
    return count + 1 + (closed ? 0 : drawnWhenUnknown(e.elements as Element[]))
  }, 0)
}

describe('each of tetera-ui-api’s examples', () => {
  const files = Object.entries(examples)

  it('is found, one for each kind', () => {
    expect(files.length).toBe(12)
  })

  for (const [file, panel] of files) {
    const name = file.split('/').pop()
    it(`is drawn, each element while its condition holds: ${name}`, async () => {
      const service = new Service(served(panel, 'camera'))
      const m = show(service, panel)
      const elements = each(panel.elements)
      expect(elements.every(isKnown)).toBe(true)
      await until(() => expect(m.all('[data-kind]').length).toBe(drawnWhenUnknown(panel.elements)))
      const broken = elements.filter(
        (e) =>
          (e as { broken?: boolean }).broken === true && (!e.when || holds(e.when, () => null)),
      )
      await until(() => expect(m.all('[data-broken]').length).toBe(broken.length))
      expect(m.all('.unknown-kind')).toEqual([])
    })
  }
})

describe('a condition', () => {
  it('shows its element, and hides it, as the property it reads changes', async () => {
    const service = new Service({
      camera: {
        properties: { mode: { type: 'string', observable: true }, gain: { type: 'number' } },
        values: { mode: 'simple', gain: 1 },
      },
      stage: {
        properties: { moving: { type: 'boolean', observable: true } },
        values: { moving: false },
      },
    })
    const m = show(service, {
      elements: [
        { kind: 'value', property: 'gain', label: 'Gain' },
        {
          kind: 'group',
          title: 'Advanced',
          when: { not: { equals: { property: 'mode', value: 'simple' } } },
          elements: [{ kind: 'number', property: 'gain', label: 'Gain' }],
        },
        {
          kind: 'value',
          property: 'mode',
          label: 'Mode',
          when: { equals: { thing: 'stage', property: 'moving', value: true } },
        },
      ],
    })
    await until(() => expect(m.all('[data-kind]').map((e) => e.dataset.kind)).toEqual(['value']))
    await until(() => expect(service.observed('camera') && service.observed('stage')).toBe(true))
    service.tell('camera', 'mode', 'expert')
    await until(() =>
      expect(m.all('[data-kind]').map((e) => e.dataset.kind)).toEqual(['value', 'group', 'number']),
    )
    service.tell('stage', 'moving', true)
    await until(() => expect(m.all('[data-kind]').length).toBe(4))
    service.tell('camera', 'mode', 'simple')
    await until(() =>
      expect(m.all('[data-kind]').map((e) => e.dataset.kind)).toEqual(['value', 'value']),
    )
  })
})

describe('an element of a kind this app doesn’t know', () => {
  it('is drawn as a note, and the rest of the panel as usual', async () => {
    const service = new Service({ camera: {} })
    const m = show(service, {
      elements: [
        { kind: 'gauge', property: 'temperature', needle: 'red' },
        { kind: 'help', text: [{ text: 'Still here.' }] },
      ],
    })
    expect(m.find('.unknown-kind').textContent?.trim()).toBe(
      'This part of the panel, a “gauge”, needs a newer version of the app.',
    )
    expect(m.find('[data-kind="help"]').textContent).toBe('Still here.')
  })
})

describe('a group', () => {
  it('is named by its heading when titled, a level down within another, in a row if asked', async () => {
    const service = new Service({ camera: { properties: { flip: { type: 'boolean' } } } })
    const m = show(service, {
      elements: [
        {
          kind: 'group',
          title: 'Image',
          elements: [
            {
              kind: 'group',
              title: 'Orientation',
              layout: 'row',
              elements: [{ kind: 'toggle', property: 'flip', label: 'Flip' }],
            },
            { kind: 'group', layout: 'row', elements: [] },
          ],
        },
      ],
    })
    const groups = m.all('[role="group"]')
    expect(groups.length).toBe(2)
    const [outer, inner] = groups.map((g) =>
      document.getElementById(g.getAttribute('aria-labelledby')!),
    )
    expect([outer?.tagName, outer?.textContent?.trim()]).toEqual(['H3', 'Image'])
    expect([inner?.tagName, inner?.textContent?.trim()]).toEqual(['H4', 'Orientation'])
    expect(m.all('.elements.row').length).toBe(2)
  })

  it('folds under its title, closed or open at first, its elements drawn only while open', async () => {
    const service = new Service({ camera: { properties: { denoise: { type: 'boolean' } } } })
    const m = show(service, {
      elements: [
        {
          kind: 'group',
          title: 'Advanced',
          fold: 'closed',
          elements: [{ kind: 'toggle', property: 'denoise', label: 'Reduce noise' }],
        },
        {
          kind: 'group',
          title: 'Basic',
          fold: 'open',
          elements: [{ kind: 'help', text: [{ text: 'Open.' }] }],
        },
      ],
    })
    const titles = m.all<HTMLButtonElement>('h3 button')
    expect(titles.map((t) => [t.textContent?.trim(), t.getAttribute('aria-expanded')])).toEqual([
      ['Advanced', 'false'],
      ['Basic', 'true'],
    ])
    expect(m.all('[role="switch"]')).toEqual([])
    expect(m.find('[data-kind="help"]').textContent).toBe('Open.')
    titles[0]!.click()
    await until(() => expect(m.all('[role="switch"]').length).toBe(1))
  })
})

describe('rich text', () => {
  it('is bold, italic and linked, and links only to the web, opened in a new tab, as it says', async () => {
    const service = new Service({ camera: {} })
    const m = show(service, {
      elements: [
        {
          kind: 'help',
          text: [
            { text: 'Dark frames are ' },
            { text: 'subtracted', bold: true },
            { text: ' first; see ' },
            { text: 'the guide', href: 'https://example.org/darks', italic: true },
            { text: ' or ' },
            { text: 'this', href: 'javascript:alert(1)' },
          ],
          bullets: [[{ text: 'Cover the light path.' }]],
        },
      ],
    })
    expect(m.find('strong').textContent).toBe('subtracted')
    const links = m.all<HTMLAnchorElement>('a')
    expect(links.length).toBe(1)
    expect([links[0]!.href, links[0]!.target, links[0]!.rel]).toEqual([
      'https://example.org/darks',
      '_blank',
      'noopener noreferrer',
    ])
    expect(links[0]!.querySelector('em')?.textContent).toBe('the guide')
    expect(links[0]!.querySelector('.visually-hidden')?.textContent).toBe(' (opens in a new tab)')
    expect(m.find('p').textContent).toBe(
      'Dark frames are subtracted first; see the guide (opens in a new tab) or this',
    )
    expect(m.find('li').textContent).toBe('Cover the light path.')
  })
})

describe('a progress bar and a value', () => {
  it('say how far, and what, in words, and nothing known until it is', async () => {
    const service = new Service({
      jobs: {
        properties: {
          fraction: { type: 'number' },
          sites: { type: 'number' },
          temperature: { type: 'number' },
          position: { type: 'object' },
          pending: { type: 'number' },
        },
        values: { fraction: 0.25, sites: 12, temperature: 21.456, position: { x: 10, y: 20 } },
      },
    })
    service.server.routes.set('GET /api/v1/jobs/pending', () => new Promise(() => undefined))
    const m = show(
      service,
      {
        elements: [
          { kind: 'progress', property: 'fraction', label: 'Stitching' },
          { kind: 'progress', property: 'sites', label: 'Sites', max: 40 },
          { kind: 'progress', property: 'pending', label: 'Waiting' },
          { kind: 'value', property: 'temperature', label: 'Sensor', unit: '°C', decimals: 1 },
          { kind: 'value', property: 'position', label: 'Position', help: 'Where it is.' },
          { kind: 'value', property: 'pending', label: 'Pending' },
        ],
      },
      'jobs',
    )
    await until(() =>
      expect(m.all('.amount').map((a) => a.textContent)).toEqual([
        '25%',
        '12 of 40',
        'Not known yet',
      ]),
    )
    const bars = m.all<HTMLProgressElement>('progress')
    expect(bars.map((b) => b.getAttribute('value'))).toEqual(['0.25', '12', null])
    expect(
      bars.map((b) => document.getElementById(b.getAttribute('aria-labelledby')!)?.textContent),
    ).toEqual(['Stitching', 'Sites', 'Waiting'])
    await until(() =>
      expect(m.all('dd').map((d) => d.textContent)).toEqual([
        '21.5 °C',
        'x: 10, y: 20',
        'Not read yet',
      ]),
    )
    expect(m.all('dt').map((d) => d.textContent)).toEqual(['Sensor', 'Position', 'Pending'])
    expect(m.find('[data-kind="value"] .hint').textContent?.trim()).toBe('Where it is.')
  })
})

describe('a small live stream', () => {
  /** Frames decoded as the browser would, without a decoder: each one a bitmap of its size. */
  function decodeAll(): void {
    vi.stubGlobal('createImageBitmap', async () => ({
      width: 4,
      height: 3,
      close: () => undefined,
    }))
  }

  it('draws the camera’s small stream, each frame counted, named for those who can’t see it', async () => {
    decodeAll()
    const service = new Service({ camera: { streams: ['lores_mjpeg_stream', 'mjpeg_stream'] } })
    const streams: { push(frame: Uint8Array): void }[] = []
    service.server.routes.set('GET /api/v1/camera/lores_mjpeg_stream', (r) => {
      const stream = service.server.mjpegStream(r)
      streams.push(stream)
      return stream.response
    })
    const m = show(service, { elements: [{ kind: 'stream', label: 'The sample, live' }] })
    const canvas = m.find<HTMLCanvasElement>('canvas')
    expect(canvas.getAttribute('role')).toBe('img')
    expect(canvas.getAttribute('aria-label')).toBe('The sample, live')
    await until(() =>
      expect(m.find('[role="status"]').textContent).toBe('Connecting to the camera…'),
    )
    await until(() => expect(streams.length).toBe(1))
    streams[0]!.push(jpeg(1))
    await until(() => expect(canvas.dataset.frames).toBe('1'))
    expect(m.all('.cover'), 'nothing over the image once it is live').toEqual([])
    streams[0]!.push(jpeg(2))
    await until(() => expect(canvas.dataset.frames).toBe('2'))
    expect([canvas.width, canvas.height]).toEqual([4, 3])
  })

  it('is the preview’s, for the instrument’s camera, where ADR-0021 puts it', async () => {
    decodeAll()
    const service = new Service({ camera: {}, preview: { streams: ['lores_mjpeg_stream'] } })
    service.server.routes.set('GET /api/v1/preview/lores_mjpeg_stream', (r) => {
      const stream = service.server.mjpegStream(r)
      stream.push(jpeg(1))
      return stream.response
    })
    const m = show(service, { elements: [{ kind: 'stream' }] })
    const canvas = m.find<HTMLCanvasElement>('canvas')
    expect(canvas.getAttribute('aria-label')).toBe('The live image from camera')
    await until(() => expect(canvas.dataset.frames).toBe('1'))
  })

  it('watches its stream only while the page is shown, and again once it is', async () => {
    decodeAll()
    let hidden = false
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      get: () => (hidden ? 'hidden' : 'visible'),
    })
    try {
      const service = new Service({ camera: { streams: ['lores_mjpeg_stream'] } })
      const asked: { signal: AbortSignal | undefined }[] = []
      service.server.routes.set('GET /api/v1/camera/lores_mjpeg_stream', (r) => {
        asked.push(r)
        const stream = service.server.mjpegStream(r)
        stream.push(jpeg(asked.length))
        return stream.response
      })
      const m = show(service, { elements: [{ kind: 'stream' }] })
      const canvas = m.find<HTMLCanvasElement>('canvas')
      await until(() => expect(canvas.dataset.frames).toBe('1'))
      hidden = true
      document.dispatchEvent(new Event('visibilitychange'))
      // The stream stops `FRAMES_LINGER` after its last viewer has left: on the clock, not on
      // `until`'s tries, which move it a few milliseconds each.
      await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
      await until(() => expect(asked[0]?.signal?.aborted).toBe(true))
      hidden = false
      document.dispatchEvent(new Event('visibilitychange'))
      await until(() => expect(canvas.dataset.frames).toBe('2'))
      expect(asked.length).toBe(2)
    } finally {
      Reflect.deleteProperty(document, 'visibilityState')
    }
  })

  it('says why there is no image when its camera has no stream', async () => {
    const service = new Service({ camera: {}, 'camera.2': {} })
    const m = show(service, { elements: [{ kind: 'stream', camera: 'camera.2' }] })
    await until(() =>
      expect(m.find('[role="status"]').textContent).toBe(
        'The live image isn’t available: camera.2 has none.',
      ),
    )
  })
})

describe('a Thing’s panel', () => {
  const panel: Panel = {
    elements: [
      { kind: 'toggle', property: 'flip', label: 'Flip' },
      { kind: 'button', action: 'reset', label: 'Reset', refresh: true },
    ],
  }
  const camera = (served: unknown = panel): ServedThing => ({
    properties: { flip: { type: 'boolean' }, [SETTINGS_UI]: { type: 'object', readOnly: true } },
    actions: { reset: {} },
    values: { flip: true, [SETTINGS_UI]: served },
  })

  function open(service: Service, thing = 'camera'): Mounted {
    const m = mountWith(service, ThingPanel, { thing })
    mounted.push(m)
    return m
  }

  it('is read as it is drawn, and again when a button that changes it has run', async () => {
    const service = new Service({ camera: camera() })
    const m = open(service)
    expect(m.find('[role="status"]').textContent).toBe('Reading the panel…')
    await until(() =>
      expect(m.all('[data-kind]').map((e) => e.dataset.kind)).toEqual(['toggle', 'button']),
    )
    expect(service.reads('camera', SETTINGS_UI)).toBe(1)
    service.values.camera![SETTINGS_UI] = {
      elements: [...panel.elements, { kind: 'help', text: [{ text: 'Reset.' }] }],
    }
    const reset = await until(() => {
      const found = m.find<HTMLButtonElement>('button.button')
      expect(found.disabled).toBe(false)
      return found
    })
    reset.click()
    const run = await until(() => service.runs[0] ?? expect.fail('no run yet'))
    run.end('completed')
    await until(() => expect(m.all('[data-kind]').length).toBe(3))
    expect(service.reads('camera', SETTINGS_UI)).toBe(2)
  })

  it('says so when the service doesn’t serve the Thing, or it serves no panel', async () => {
    const service = new Service({ camera: { properties: { flip: { type: 'boolean' } } } })
    const none = open(service)
    await until(() =>
      expect(none.find('.notice .title').textContent).toBe('Note: camera has no panel'),
    )
    none.unmount()
    mounted.pop()
    const missing = open(service, 'stage')
    await until(() =>
      expect(missing.find('.notice .title').textContent).toBe('Warning: There is no stage'),
    )
  })

  it('says why it couldn’t be read, and reads it again when asked', async () => {
    const service = new Service({ camera: camera() })
    service.server.routes.set(`GET /api/v1/camera/${SETTINGS_UI}`, () =>
      Response.json({ detail: 'the panel is being rebuilt' }, { status: 409 }),
    )
    const m = open(service)
    await until(() =>
      expect(m.find('.notice .title').textContent).toBe('Failed: Couldn’t read camera’s panel'),
    )
    expect(m.find('.notice .text p').textContent).toBe('the panel is being rebuilt')
    service.server.routes.set(`GET /api/v1/camera/${SETTINGS_UI}`, () => Response.json(panel))
    m.find<HTMLButtonElement>('.notice button').click()
    await until(() => expect(m.all('[data-kind]').length).toBe(2))
  })

  it('says so when what it serves isn’t a panel', async () => {
    const service = new Service({ camera: camera(['not', 'a', 'panel']) })
    const m = open(service)
    await until(() =>
      expect(m.find('.notice .title').textContent).toBe('Failed: camera’s panel can’t be drawn'),
    )
  })
})
