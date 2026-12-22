// The shell (P1.11), as `main.ts` mounts it (ADR-0007): its root, and what it adds to the app,
// which `main.ts` gives Pinia first. The router, on the URL's hash; the connection's state, which
// stays connected until P1.10's client is wired in `unwired`'s place; and the status indicator,
// P1.21's, once its file is there.
import type { App, Component } from 'vue'
import AppShell from './AppShell.vue'
import { CONNECTION, unwired } from './connection'
import { createAppRouter } from './router'
import { STATUS_INDICATOR } from './status'

const indicators = import.meta.glob<Component>('../features/status/StatusIndicator.vue', {
  eager: true,
  import: 'default',
})

/** The shell's root: the rail, and the tab the route names. */
export const root: Component = AppShell

/** Adds the shell's router, the connection's state and the status indicator to `app`. */
export function install(app: App): void {
  app.use(createAppRouter())
  app.provide(CONNECTION, unwired)
  app.provide(STATUS_INDICATOR, Object.values(indicators)[0])
}
