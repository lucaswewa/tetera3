// The shell (P1.11), as `main.ts` mounts it (ADR-0007): its root, and what it adds to the app,
// which `main.ts` gives Pinia first. The router, on the URL's hash; P1.10's client, provided for
// the whole app, and its connection, started, whose state the banner shows (ADR-0022); and the
// status indicator, P1.21's, once its file is there.
import { computed, type App, type Component } from 'vue'
import { provideClient, useClient, useConnectionStore, type Client } from '../api'
import AppShell from './AppShell.vue'
import { CONNECTION } from './connection'
import { createAppRouter } from './router'
import { STATUS_INDICATOR } from './status'

const indicators = import.meta.glob<Component>('../features/status/StatusIndicator.vue', {
  eager: true,
  import: 'default',
})

/** The shell's root: the rail, and the tab the route names. */
export const root: Component = AppShell

/**
 * Adds the shell's router, the client, the connection's state and the status indicator to `app`.
 * The client is the page's own, P1.10's `useClient` outside a component, so that whatever asks for
 * one has the same; a test gives its own.
 */
export function install(app: App, client: Client = useClient()): void {
  app.use(createAppRouter())
  provideClient(app, client)
  // In the app's context, so that the store finds the app's Pinia and the client provided.
  const connection = app.runWithContext(() => useConnectionStore())
  app.provide(
    CONNECTION,
    computed(() => connection.shown),
  )
  app.provide(STATUS_INDICATOR, Object.values(indicators)[0])
}
