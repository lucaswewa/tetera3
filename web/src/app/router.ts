// The app's router (P1.11), after microscope's: a route per tab, `#/<id>`, showing the tab's view
// from `src/views`, which its feature's phase replaces. Each takes one more part, which is its
// view's to read, for sections of its own, as Settings' are in microscope (`#/settings/display`):
// a feature adds them without changing the router. `/`, and any path that is no tab's, go to View.
// The routes are in the URL's hash, as the server serves the app at `/` and its files under
// `/assets/` alone (ADR-0015).
import type { Component } from 'vue'
import { createRouter, createWebHashHistory, type Router, type RouterHistory } from 'vue-router'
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
import { TABS, type TabId } from './tabs'

/** Each tab's view, as a test may give its own. */
export type Views = Readonly<Record<TabId, Component>>

/** Each tab's view. */
const VIEWS: Views = {
  view: View,
  control: Control,
  'slide-scan': SlideScan,
  sequence: Sequence,
  gallery: Gallery,
  workspace: Workspace,
  settings: Settings,
  logging: Logging,
  about: About,
  power: Power,
}

/**
 * The router, on the URL's hash and showing each tab's view from `src/views`, unless a test gives
 * it another history or other views.
 */
export function createAppRouter(
  history: RouterHistory = createWebHashHistory(),
  views: Views = VIEWS,
): Router {
  return createRouter({
    history,
    routes: [
      ...TABS.map((tab) => ({
        path: `/${tab.id}/:section?`,
        name: tab.id,
        component: views[tab.id],
      })),
      // Any path that is no tab's, `/` among them.
      { path: '/:unknown(.*)*', redirect: { name: 'view' } },
    ],
  })
}
