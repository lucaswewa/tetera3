// The service, as the shell's tests have it (P1.11): a stub in the browser's context, so that no
// server is started. It answers the connection's contact and heartbeat (P1.10, ADR-0022) with no
// Things, so that the connection is made at once and the banner stays away. It stops answering,
// as a service that has stopped, and answers again, for the banner's states. P1.10's own tests
// start a real service (e2e/api/service.ts).
import { test as base, type Route } from '@playwright/test'

/** How often the connection's heartbeat reads `things/`, ms: P1.10's `HEARTBEAT`. */
export const HEARTBEAT = 2_000

/** How long after the last contact the connection is lost, ms: P1.10's `LOST_AFTER`. */
export const LOST_AFTER = 5_000

/** The longest wait before contact is tried again, ms: P1.10's `LONGEST_CONTACT_RETRY`. */
export const LONGEST_CONTACT_RETRY = 4_000

/** The answers, by path: the connection's two reads, of a service that serves no Thing. */
const ANSWERS: ReadonlyMap<string, unknown> = new Map([
  ['/api/v1/things/', {}],
  ['/api/v1/thing_descriptions/', {}],
])

/** The stub. */
export class StubService {
  #answering = true

  /** Stops answering: each request fails, as one to a service that has stopped does. */
  stop(): void {
    this.#answering = false
  }

  /** Answers again. */
  restart(): void {
    this.#answering = true
  }

  /** Answers `route`: what isn't one of the connection's reads isn't found. */
  async answer(route: Route): Promise<void> {
    if (!this.#answering) return route.abort('connectionrefused')
    const request = route.request()
    const path = new URL(request.url()).pathname
    if (request.method() === 'GET' && ANSWERS.has(path)) {
      return route.fulfill({ json: ANSWERS.get(path) })
    }
    return route.fulfill({
      status: 404,
      contentType: 'application/problem+json',
      body: JSON.stringify({ title: 'Not Found', status: 404, detail: `no ${path} here` }),
    })
  }
}

/** The shell's tests' `test`: each with the stub, answering, before its page opens. */
export const test = base.extend<{ service: StubService }>({
  service: [
    async ({ context }, use) => {
      const service = new StubService()
      await context.route('**/api/v1/**', (route) => service.answer(route))
      await use(service)
    },
    { auto: true },
  ],
})

export { expect } from '@playwright/test'
