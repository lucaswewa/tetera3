// The tabs and the router: Q12's tabs in the rail's order, each with its icon, its route and its
// view; `/` and what is no tab's go to View; a section is the tab's.
import { describe, expect, it } from 'vitest'
import { createMemoryHistory } from 'vue-router'
import About from '../views/About.vue'
import Control from '../views/Control.vue'
import Gallery from '../views/Gallery.vue'
import Logging from '../views/Logging.vue'
import Power from '../views/Power.vue'
import Sequence from '../views/Sequence.vue'
import Settings from '../views/Settings.vue'
import SlideScan from '../views/SlideScan.vue'
import View from '../views/View.vue'
import Workspace from '../views/Workspace.vue'
import { createAppRouter } from './router'
import { TAB_IDS, TABS, tabNamed } from './tabs'

describe('the tabs', () => {
  it('are the rail of plan Q12, the working ones at the top and the instrument’s below', () => {
    const labels = (group: string) => TABS.filter((t) => t.group === group).map((t) => t.label)
    expect(labels('top')).toEqual([
      'View',
      'Control',
      'Slide Scan',
      'Sequence',
      'Gallery',
      'Workspace',
    ])
    expect(labels('bottom')).toEqual(['Settings', 'Logging', 'About', 'Power'])
    expect(TABS.map((t) => t.id)).toEqual([...TAB_IDS])
  })

  it('each have an icon, read from its file', () => {
    for (const tab of TABS) {
      expect(tab.icon.viewBox, tab.id).toBe('0 -960 960 960')
      expect(tab.icon.paths.length, tab.id).toBeGreaterThan(0)
    }
    expect(new Set(TABS.map((t) => t.icon.paths.join())).size).toBe(TABS.length)
  })

  it('are found by their routes’ names', () => {
    expect(tabNamed('slide-scan')?.label).toBe('Slide Scan')
    for (const name of ['Slide Scan', 'nothing', undefined, Symbol('view')]) {
      expect(tabNamed(name), String(name)).toBeUndefined()
    }
  })
})

describe('the router', () => {
  const VIEWS = {
    View,
    Control,
    SlideScan,
    Sequence,
    Gallery,
    Workspace,
    Settings,
    Logging,
    About,
    Power,
  }

  it('has a route for each tab, named by it, at `/<id>`, showing its view', async () => {
    const router = createAppRouter(createMemoryHistory())
    const views = Object.values(VIEWS)
    for (const [i, id] of TAB_IDS.entries()) {
      await router.push(`/${id}`)
      const route = router.currentRoute.value
      expect(route.name).toBe(id)
      expect(route.matched.at(-1)?.components?.default).toBe(views[i])
      expect(router.resolve({ name: id }).path).toBe(`/${id}`)
    }
  })

  it('goes to View from `/`, and from any path that is no tab’s', async () => {
    const router = createAppRouter(createMemoryHistory())
    for (const path of ['/', '/nowhere', '/dev/gallery', '/control/a/b', '/View']) {
      await router.push('/about')
      await router.push(path)
      expect(router.currentRoute.value.name, path).toBe('view')
    }
  })

  it('gives a tab’s view the section after its name', async () => {
    const router = createAppRouter(createMemoryHistory())
    await router.push('/settings/display')
    expect(router.currentRoute.value.name).toBe('settings')
    expect(router.currentRoute.value.params.section).toBe('display')
    await router.push('/settings')
    expect(router.currentRoute.value.params.section).toBeFalsy()
  })

  it('routes in the URL’s hash, as the server serves only `/` and `/assets/`', () => {
    const router = createAppRouter()
    expect(router.resolve({ name: 'control' }).href).toBe('#/control')
  })
})
