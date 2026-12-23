// Mounting the shell in a unit test (P1.11), as `main.ts` and `install` do, but with the router on
// a memory history at the path given, and the connection's state and the status indicator the
// test's own. On happy-dom, with Vue's own `createApp`, as `src/ui/testing.ts` mounts a component.
// Each tab shows a stub, its label as a heading: the views in `src/views` are their features'
// phases', and what they need or register is no part of the shell's tests.
import { createPinia } from 'pinia'
import { createApp, defineComponent, h, ref, type Component, type Ref } from 'vue'
import { createMemoryHistory, type Router } from 'vue-router'
import type { ShownState } from '../api'
import AppShell from './AppShell.vue'
import { CONNECTION } from './connection'
import { createAppRouter, type Views } from './router'
import { STATUS_INDICATOR } from './status'
import { TABS, type TabId } from './tabs'

/**
 * Each tab's stub view: a component with state, not a function, as the router's view looks at
 * the component it unmounts.
 */
const STUBS = Object.fromEntries(
  TABS.map((tab): [TabId, Component] => [tab.id, defineComponent(() => () => h('h1', tab.label))]),
) as Views

/** The shell mounted in the document. */
export interface MountedShell {
  /** The element it is mounted in. */
  readonly root: HTMLElement
  readonly router: Router
  /** The connection's state it shows, which the test may change. */
  readonly connection: Ref<ShownState>
  unmount(): void
}

/** What a test may give the shell. */
export interface ShellOptions {
  /** Drawn in the status indicator's place. */
  readonly status?: Component
  /** Routes added before it starts, for views of the test's own. */
  readonly routes?: readonly { path: string; name: string; component: Component }[]
}

/** The shell, at `path`, once its first route is shown. */
export async function mountShell(
  path = '/view',
  options: ShellOptions = {},
): Promise<MountedShell> {
  const router = createAppRouter(createMemoryHistory(), STUBS)
  for (const route of options.routes ?? []) router.addRoute(route)
  // Before the router is given to the app, so the app starts there.
  await router.push(path)
  const connection = ref<ShownState>('connected')
  const app = createApp(AppShell)
  app.use(createPinia())
  app.use(router)
  app.provide(CONNECTION, connection)
  app.provide(STATUS_INDICATOR, options.status)
  const root = document.createElement('div')
  document.body.append(root)
  app.mount(root)
  await router.isReady()
  return {
    root,
    router,
    connection,
    unmount() {
      app.unmount()
      root.remove()
    },
  }
}
