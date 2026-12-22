// The dev server in front of the service (ADR-0022): the API under /api/v1, and teta-wot's pages
// at the root, go on to the test's own service, its WebSockets too; without one, nothing goes on.
import { API_PREFIX, expect, test } from './service.js'

test('teta-wot’s pages answer at the root, and the API under /api/v1', async ({
  page,
  service,
}) => {
  const document = await page.request.get('/openapi.json')
  expect(document.ok()).toBe(true)
  // Through the dev server, the service's document, as the service itself gives it.
  const own = (await (await fetch(`${service.url}/openapi.json`)).json()) as {
    paths: Record<string, unknown>
  }
  expect(await document.json()).toEqual(own)
  expect(Object.keys(own.paths)).toContain(`${API_PREFIX}/things/`)
  for (const docs of ['/docs', '/redoc']) {
    const answer = await page.request.get(docs)
    expect(answer.ok(), docs).toBe(true)
    expect(answer.headers()['content-type'], docs).toContain('text/html')
  }
  expect((await page.request.get('/.well-known/wot')).ok()).toBe(true)
  const things = await page.request.get(`${API_PREFIX}/things/`)
  expect(things.ok()).toBe(true)
  expect(await things.json()).toEqual(expect.any(Object))
})

test('without a service named, each answers 502 at once, and none reaches one on 5000', async ({
  playwright,
  baseURL,
}) => {
  const request = await playwright.request.newContext({ baseURL })
  try {
    for (const path of [`${API_PREFIX}/things/`, '/openapi.json', '/docs', '/.well-known/wot']) {
      const answer = await request.get(path)
      expect(answer.status(), path).toBe(502)
      expect(await answer.text(), path).toContain('no tetera-service cookie')
    }
  } finally {
    await request.dispose()
  }
})

test.describe('with the simulated stage', () => {
  test.use({ serviceDevices: { stage: 'sim-stage' } })

  test('a Thing’s WebSocket opens through the dev server', async ({ page, service, baseURL }) => {
    // What the service serves, asked straight: none until the simulated stage registers (P1.01).
    const listed = await fetch(`${service.url}${API_PREFIX}/things/`)
    const things = Object.keys((await listed.json()) as Record<string, unknown>)
    test.skip(things.length === 0, 'the service serves no Thing yet')
    await page.goto('/')
    const at = `${baseURL!.replace(/^http/, 'ws')}${API_PREFIX}/${things[0]}/ws`
    const opened = await page.evaluate(
      (url) =>
        new Promise<boolean>((resolve) => {
          const socket = new WebSocket(url)
          socket.onopen = () => {
            socket.close()
            resolve(true)
          }
          socket.onerror = () => resolve(false)
        }),
      at,
    )
    expect(opened).toBe(true)
  })
})
