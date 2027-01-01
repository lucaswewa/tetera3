// The Gallery at a dataset's path (P4.09), on P1.11's router and the URL's hash, as the app has it:
// `#/gallery/<dataset>` opens that dataset's viewer, whether its card is on the page or not, as a
// link from another tab does; closing it goes back to `#/gallery`, back along the history when a
// card put the viewer's path on it, or in its place when the viewer was opened at its path; the
// browser's Back closes it; and a dataset that can't be viewed is said, and the tab's path put back.
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, type Component } from 'vue'
import { RouterView, createWebHashHistory, type Router } from 'vue-router'
import { provideClient, useConnectionStore } from '../../api'
import { createAppRouter, type Views } from '../../app/router'
import { provideShortcuts } from '../../app/shortcuts'
import { TABS, type TabId } from '../../app/tabs'
import { press, until } from '../../ui/testing'
import Gallery from '../../views/Gallery.vue'
import { GalleryService, datasetId, entry } from './testing'

/** Each other tab's stub view. */
const STUBS = Object.fromEntries(
  TABS.map((tab): [TabId, Component] => [tab.id, defineComponent(() => () => h('h1', tab.label))]),
) as Views

const unmounts: (() => void)[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  localStorage.clear()
})
afterEach(() => {
  for (const unmount of unmounts.splice(0)) unmount()
  vi.useRealTimers()
  localStorage.clear()
  document.body.innerHTML = ''
})

/**
 * The app's router at `hash`, as a browser opens a link to it: a new page, with no history of the
 * app's before it; and the Gallery tab in the app, with Pinia and `service`'s client.
 */
async function openedAt(service: GalleryService, hash: string) {
  window.history.replaceState(null, '', `/${hash}`)
  const router: Router = createAppRouter(createWebHashHistory(), { ...STUBS, gallery: Gallery })
  const root = document.createElement('div')
  document.body.append(root)
  const Host = defineComponent(() => {
    provideShortcuts()
    return () => h('main', h(RouterView))
  })
  const app = createApp(Host)
  const pinia = createPinia()
  app.use(pinia)
  app.use(router)
  provideClient(app, service.client)
  setActivePinia(pinia)
  app.mount(root)
  await router.isReady()
  let mounted = true
  const unmount = () => {
    if (!mounted) return
    mounted = false
    app.runWithContext(() => useConnectionStore().connection.stop())
    app.unmount()
    root.remove()
  }
  unmounts.push(unmount)
  return { router, unmount }
}

const viewer = () => document.querySelector<HTMLElement>('.viewer')
const viewing = () => viewer()?.querySelector('h2')?.textContent
const names = () => [...document.querySelectorAll('article.card h2')].map((h) => h.textContent)
const notices = () => document.querySelector('.notices')?.textContent ?? ''
const view = (name: string) => {
  const found = document.querySelector<HTMLButtonElement>(`button[aria-label="View ${name}"]`)
  if (found === null) throw new Error(`no card views ${name}`)
  return found
}

describe('the Gallery at a dataset’s path', () => {
  it('opens that dataset’s viewer, and closing it puts the tab’s path in its place', async () => {
    const service = new GalleryService([entry(3), entry(2), entry(1)])
    await openedAt(service, `#/gallery/${datasetId(2)}`)
    await until(() => expect(viewing()).toBe('Capture 2'))
    await until(() => expect(document.activeElement).toBe(viewer()))
    // On the page: its entry was had from the list.
    expect(service.inputs('details').map((input) => input.dataset)).not.toContain(datasetId(1))
    const length = window.history.length
    press(viewer() as HTMLElement, 'Escape')
    await until(() => expect(viewer()).toBeNull())
    await until(() => expect(window.location.hash).toBe('#/gallery'))
    expect(window.history.length).toBe(length)
    expect(names()).toEqual(['Capture 3', 'Capture 2', 'Capture 1'])
  })

  it('puts the viewer’s path on the history as a card opens it, and goes back as it closes', async () => {
    const service = new GalleryService([entry(2), entry(1)])
    const { router } = await openedAt(service, '#/gallery')
    await until(() => expect(names()).toEqual(['Capture 2', 'Capture 1']))
    const length = window.history.length
    const card = view('Capture 1')
    card.focus()
    card.click()
    await until(() => expect(window.location.hash).toBe(`#/gallery/${datasetId(1)}`))
    await until(() => expect(viewing()).toBe('Capture 1'))
    expect(window.history.length).toBe(length + 1)
    press(viewer() as HTMLElement, 'Escape')
    await until(() => expect(window.location.hash).toBe('#/gallery'))
    await until(() => expect(viewer()).toBeNull())
    await until(() => expect(document.activeElement).toBe(card))
    // Back, not another path: forward goes to the viewer again.
    expect(window.history.length).toBe(length + 1)
    router.forward()
    await until(() => expect(viewing()).toBe('Capture 1'))
  })

  it('closes the viewer as the browser goes back', async () => {
    const service = new GalleryService([entry(1)])
    const { router } = await openedAt(service, '#/gallery')
    await until(() => expect(names()).toEqual(['Capture 1']))
    view('Capture 1').click()
    await until(() => expect(viewing()).toBe('Capture 1'))
    router.back()
    await until(() => expect(viewer()).toBeNull())
    expect(window.location.hash).toBe('#/gallery')
  })

  it('opens from another tab’s link, as P4.08’s Sequence tab links to it', async () => {
    const service = new GalleryService([entry(1, { kind: 'sequence', name: 'Timelapse 1' })])
    const { router } = await openedAt(service, '#/sequence')
    await until(() => expect(document.querySelector('h1')?.textContent).toBe('Sequence'))
    await router.push(`/gallery/${datasetId(1)}`)
    await until(() => expect(viewing()).toBe('Timelapse 1'))
  })

  it('opens a dataset not on the page, from its details', async () => {
    // 60 of them: the oldest is on a later page.
    const service = new GalleryService(Array.from({ length: 60 }, (_, i) => entry(60 - i)))
    await openedAt(service, `#/gallery/${datasetId(1)}`)
    await until(() => expect(viewing()).toBe('Capture 1'))
    expect(service.inputs('details')).toContainEqual({ dataset: datasetId(1) })
    expect(names()).not.toContain('Capture 1')
  })

  it('says a dataset it can’t find, and puts the tab’s path back', async () => {
    const service = new GalleryService([entry(1)])
    service.failing.set('details', 'there is no such dataset')
    await openedAt(service, `#/gallery/${datasetId(9)}`)
    await until(() => expect(notices()).toContain('The dataset can’t be viewed'))
    expect(notices()).toContain('there is no such dataset')
    await until(() => expect(window.location.hash).toBe('#/gallery'))
    expect(viewer()).toBeNull()
  })

  it('says a dataset with nothing to view, and puts the tab’s path back', async () => {
    const service = new GalleryService([
      entry(2, { name: 'Notes', viewer: { type: 'none' } }),
      entry(1, { kind: 'sequence', name: 'Timelapse 1', frames: 0 }),
    ])
    const first = await openedAt(service, `#/gallery/${datasetId(2)}`)
    await until(() => expect(notices()).toContain('Notes has nothing to view'))
    expect(notices()).toContain('Its card type has no viewer.')
    await until(() => expect(window.location.hash).toBe('#/gallery'))
    first.unmount()
    await openedAt(service, `#/gallery/${datasetId(1)}`)
    await until(() => expect(notices()).toContain('Timelapse 1 has nothing to view'))
    expect(notices()).toContain('It has no frame yet.')
    expect(viewer()).toBeNull()
  })
})
