// The View tab (P1.20), after microscope's test of its View page: the live image over the whole
// tab, under a heading a screen reader finds; its two buttons, which fit or fill the image and
// turn the stream off and on, each named for what it does; and the choices kept for the next
// visit, which starts with them.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { FRAMES_LINGER } from '../../api'
import { jpeg } from '../../api/testing'
import { until } from '../../ui/testing'
import View from '../../views/View.vue'
import { PREFERENCES_KEY } from './preferences'
import { Decoder, LiveService, Observers, mountLive, type MountedLive } from './testing'

const mounted: MountedLive[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
})

function view(service: LiveService): MountedLive {
  const m = mountLive(service, View)
  mounted.push(m)
  return m
}

const button = (m: MountedLive, label: string) =>
  m.find<HTMLButtonElement>(`.tools button[aria-label="${label}"]`)
const kept = () => JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? 'null') as unknown

describe('the View tab', () => {
  it('shows the live image over the whole tab, under its heading', async () => {
    const service = new LiveService()
    const m = view(service)
    const section = m.find('section.view-tab')
    const heading = m.find('h1')
    expect(heading.textContent).toBe('View')
    expect(heading.classList.contains('visually-hidden')).toBe(true)
    expect(section.getAttribute('aria-labelledby')).toBe(heading.id)
    expect(section.querySelector('.live-image')).not.toBeNull()
    await until(() => expect(service.watched()).toHaveLength(1))
    service.stream().push(jpeg(1))
    await until(() => expect(m.find('canvas').dataset.frames).toBe('1'))
  })

  it('fills the window with the image, and fits it again, each kept', async () => {
    const m = view(new LiveService())
    const image = () => m.find('.live-image')
    expect(image().classList.contains('fit')).toBe(true)
    button(m, 'Fill the window with the image').click()
    await nextTick()
    expect(image().classList.contains('fill')).toBe(true)
    expect(kept()).toEqual({ streamOff: false, fit: 'fill' })
    button(m, 'Fit the image in the window').click()
    await nextTick()
    expect(image().classList.contains('fit')).toBe(true)
    expect(kept()).toEqual({ streamOff: false, fit: 'fit' })
  })

  it('turns the stream off and on, from its button or from the image', async () => {
    const service = new LiveService()
    const m = view(service)
    await until(() => expect(service.watched()).toHaveLength(1))
    button(m, 'Turn the live image off').click()
    await until(() => expect(m.find('.live-image').dataset.status).toBe('off'))
    await vi.advanceTimersByTimeAsync(FRAMES_LINGER)
    await until(() => expect(service.watched()).toEqual([]))
    expect(kept()).toEqual({ streamOff: true, fit: 'fit' })
    button(m, 'Turn the live image on').click()
    await until(() => expect(service.watched()).toHaveLength(1))
    button(m, 'Turn the live image off').click()
    await until(() => expect(m.find('.live-image').dataset.status).toBe('off'))
    m.find<HTMLButtonElement>('.cover button').click()
    await until(() => expect(service.watched()).toHaveLength(1))
    expect(m.all('.tools button[aria-label="Turn the live image off"]')).toHaveLength(1)
  })

  it('starts as the last visit left it', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ streamOff: true, fit: 'fill' }))
    const service = new LiveService()
    const m = view(service)
    expect(m.find('.live-image').dataset.status).toBe('off')
    expect(m.find('.live-image').classList.contains('fill')).toBe(true)
    expect(button(m, 'Turn the live image on')).toBeDefined()
    expect(button(m, 'Fit the image in the window')).toBeDefined()
    await until(() =>
      expect(service.server.requests('GET /api/v1/thing_descriptions/')).toHaveLength(1),
    )
    expect(service.mjpeg()).toEqual([])
  })

  it('names each button by what it does, and gives its name no description too', () => {
    const m = view(new LiveService())
    const buttons = m.all<HTMLButtonElement>('.tools button')
    expect(buttons.map((b) => b.getAttribute('aria-label'))).toEqual([
      'Fill the window with the image',
      'Turn the live image off',
    ])
    for (const b of buttons) {
      expect(b.getAttribute('type')).toBe('button')
      expect(b.hasAttribute('aria-describedby'), 'its tooltip is its name').toBe(false)
      expect(b.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true')
    }
  })
})
