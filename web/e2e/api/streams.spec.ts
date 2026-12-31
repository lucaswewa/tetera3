// The app's streams over each Thing's socket (P3.15, ADR-0022), on the simulated instrument: two
// pages of the app on Control in one browser, as two tabs are, each keeping its connection, moving
// the stage and seeing it move, with a request of its own answered, as their streams hold none of
// the six connections the browser makes to the service; what Control's followers are sent at their
// busiest, the stage moving and the camera configured, and whether the service dropped any; and a
// page kept loaded across the service's restart following every Thing again, the camera's events
// among them. Each
// wait is for what the page shows, or for what the service says, never for a time.
import type { Page, TestInfo } from '@playwright/test'
import {
  DEVICES,
  FIRST_LOAD,
  axis,
  button,
  open,
  shownAt,
  stopped,
} from '../features/control/tab.js'
import { API_PREFIX, expect, test, type Service } from './service.js'

test.use({ viewport: { width: 1280, height: 800 }, serviceDevices: DEVICES })

/** A Thing's socket, as a page opened it: its Thing, whether it is open, and its text messages. */
interface Watched {
  readonly thing: string
  open: boolean
  readonly sent: string[]
  readonly told: string[]
}

/** The Things' sockets `page` opens from now on, `{thing}/ws`, as the browser sees them. */
function watchSockets(page: Page): Watched[] {
  const all: Watched[] = []
  const socket = new RegExp(`^${API_PREFIX}/([^/]+)/ws$`)
  page.on('websocket', (opened) => {
    const thing = socket.exec(new URL(opened.url()).pathname)?.[1]
    // The live image's socket is a binary stream's, not a Thing's.
    if (thing === undefined) return
    const watched: Watched = { thing, open: true, sent: [], told: [] }
    all.push(watched)
    opened.on('framesent', ({ payload }) => {
      if (typeof payload === 'string') watched.sent.push(payload)
    })
    opened.on('framereceived', ({ payload }) => {
      if (typeof payload === 'string') watched.told.push(payload)
    })
    opened.on('close', () => (watched.open = false))
  })
  return all
}

/** The Things whose sockets are open, each as many times as it has one open. */
const openThings = (all: readonly Watched[]) =>
  all
    .filter((watched) => watched.open)
    .map((watched) => watched.thing)
    .sort()

/** Whether a socket of `all`'s, opened at `from` or after, is open and asked for `event` of `thing`. */
function asksFor(all: readonly Watched[], thing: string, event: string, from = 0): boolean {
  return all.slice(from).some((watched) => {
    if (watched.thing !== thing || !watched.open) return false
    return watched.sent.some((text) => {
      const message = JSON.parse(text) as { messageType?: string; data?: object }
      return message.messageType === 'addEventSubscription' && event in (message.data ?? {})
    })
  })
}

/** What the app's own client on `page` says: `expression` of it, `client`. */
function ofClient(page: Page, expression: string): Promise<unknown> {
  return page.evaluate(
    `import('/src/api/store.ts').then(async (m) => { const client = m.useClient(); return ${expression} })`,
  )
}

/** Writes `value` to `property` of `thing`, straight, as another client does. */
async function write(service: Service, thing: string, property: string, value: unknown) {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(value),
  })
  expect(answer.ok, await answer.clone().text()).toBe(true)
}

/** Records `what` with the test's results, as `name`, and in its output. */
function measured(info: TestInfo, name: string, what: unknown) {
  const description = JSON.stringify(what)
  info.annotations.push({ type: name, description })
  console.log(`${name}: ${description}`)
}

test('two pages on Control in one browser each keep their connection, and move the stage', async ({
  page,
  context,
  service,
}) => {
  const second = await context.newPage()
  const pages = [page, second]
  const sockets = pages.map(watchSockets)
  for (const each of pages) await open(each, service)

  for (const [n, moving] of pages.entries()) {
    const shown = `x ${(n + 1) * 100}.0`
    await button(moving.getByRole('group', { name: 'Move the stage' }), 'Move right').click()
    // Each page sees it move, the one that moved it and the other.
    for (const each of pages) await expect(axis(each, 'x')).toHaveText(shown)
    await stopped(moving, service)
  }
  for (const [n, each] of pages.entries()) {
    const at = (await ofClient(each, "client.request(client.url('stage/position'))")) as {
      x: number
    }
    expect(at.x, 'a request of its own, answered').toBe(200)
    await expect(each.locator('.connection-banner')).toHaveCount(0)
    expect(await ofClient(each, 'client.openStreams'), 'the streams it holds').toBe(0)
    // One socket a Thing it follows: the stage's among them.
    const things = openThings(sockets[n] ?? [])
    expect(things).toEqual([...new Set(things)])
    expect(things).toContain('stage')
    expect(await ofClient(each, 'client.openSockets')).toBe(things.length)
  }
})

test('a page kept loaded across the service’s restart follows every Thing again, the camera’s events among them', async ({
  page,
  service,
}) => {
  const sockets = watchSockets(page)
  await open(page, service)
  // Control follows the camera's `configured`, as its exposure and gain are read again after it.
  await expect.poll(() => asksFor(sockets, 'camera', 'configured'), FIRST_LOAD).toBe(true)
  const followed = openThings(sockets)
  expect(followed).toEqual(expect.arrayContaining(['camera', 'stage']))

  await service.stop()
  await expect.poll(() => openThings(sockets), FIRST_LOAD).toEqual([])
  const before = sockets.length
  await service.restart()
  await expect.poll(() => asksFor(sockets, 'camera', 'configured', before), FIRST_LOAD).toBe(true)
  // Each Thing followed before is followed again.
  await expect
    .poll(() => openThings(sockets.slice(before)))
    .toEqual(expect.arrayContaining(followed))
  await expect(page.locator('.connection-banner')).toHaveCount(0, FIRST_LOAD)

  // The exposure set from elsewhere: the camera says it was configured, and the page hears it,
  // and shows what the camera applies.
  const camera = sockets.slice(before).find((watched) => watched.thing === 'camera' && watched.open)
  const configured = () =>
    (camera?.told ?? []).filter((text) => {
      const message = JSON.parse(text) as { messageType?: string; data?: object }
      return message.messageType === 'event' && 'configured' in (message.data ?? {})
    }).length
  const heard = configured()
  await write(service, 'camera', 'exposure', 12)
  await expect.poll(configured).toBeGreaterThan(heard)
  const exposure = page
    .getByRole('region', { name: 'Camera', exact: true })
    .getByLabel('Exposure', {
      exact: true,
    })
  await expect(exposure).toHaveValue(/^12(\.0*)?$/)

  // And the stage is followed again: moved, the page sees it.
  await button(page.getByRole('group', { name: 'Move the stage' }), 'Move right').click()
  await expect(axis(page, 'x')).toHaveText('x 100.0')
  await stopped(page, service)
  expect(await ofClient(page, 'client.openStreams')).toBe(0)
})

test('what Control’s busiest followers are told: the stage held on, and the camera configured', async ({
  page,
  service,
}, info) => {
  const dropped = service.watch(/buffer was full/)
  const sockets = watchSockets(page)
  await open(page, service)
  await expect.poll(() => asksFor(sockets, 'camera', 'configured'), FIRST_LOAD).toBe(true)
  /** How many messages `thing`'s sockets were told so far. */
  const told = (thing: string) =>
    sockets.filter((w) => w.thing === thing).reduce((n, w) => n + w.told.length, 0)

  // Held, the stage moves on, its position told each time the service reads it, and as it stops,
  // its position, state, whether it moves and its arrival, all over the one socket.
  const stage = told('stage')
  const pad = page.getByRole('group', { name: 'Move the stage' })
  await button(pad, 'Move down').hover()
  await page.mouse.down()
  await expect.poll(() => shownAt(page, 'y')).toBeGreaterThanOrEqual(2_000)
  await page.mouse.up()
  await stopped(page, service)

  // The camera configured again and again, as another client could, each told as `configured`.
  // Apart from the stage's moves, as each takes the instrument's lock.
  const camera = told('camera')
  const exposures = Array.from({ length: 30 }, (_, n) => 10 + (n % 8) * 10)
  for (const exposure of exposures) await write(service, 'camera', 'exposure', exposure)
  const shown = page.getByRole('region', { name: 'Camera', exact: true }).getByLabel('Exposure', {
    exact: true,
  })
  await expect(shown).toHaveValue(String(exposures.at(-1)))
  await expect
    .poll(() => told('camera') - camera)
    .toBeGreaterThanOrEqual(exposures.length - dropped.length)

  measured(info, 'told', {
    stage: told('stage') - stage,
    camera: told('camera') - camera,
    writes: exposures.length,
  })
  measured(info, 'dropped', dropped)
  // Whatever was dropped, the page showed where the stage stopped, and the camera's exposure.
  expect(told('stage') - stage).toBeGreaterThan(0)
})
