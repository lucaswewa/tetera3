// The service's token (ADR-0033), as the client in the page gives it, through the dev server, to
// a service that asks every caller for it, as one on the lab's network does: the descriptions,
// which anyone reads, say so; a call without it waits, however long, until the browser signs in;
// a wrong token is refused and kept nowhere; the right one is kept in the page's storage, the call
// that waited goes on, and the next visit's calls give it at once; one kept from before that the
// service no longer takes is forgotten, and asked for as refused. On loopback without a token,
// nothing changes, a token kept from before among it.
import { load, type InPage } from './page.js'
import { API_PREFIX, expect, test } from './service.js'

/** A token of the length the server makes, which isn't the service's. */
const WRONG = '0'.repeat(32)

/** The client in the page, made afresh: what a visit to the app starts with. */
async function freshClient(page: Parameters<typeof load>[0]) {
  await page.evaluate(() => {
    const held = globalThis as unknown as InPage
    held.client = held.harness.pageClient()
  })
}

test.describe('a service that asks for its token', () => {
  test.use({ serviceToken: true })

  test('says so in its descriptions, and refuses a call without it with 401', async ({
    page,
    service,
  }) => {
    const bare = await fetch(`${service.url}${API_PREFIX}/system/properties`)
    expect(bare.status).toBe(401)
    expect(bare.headers.get('www-authenticate')).toBe('Bearer realm="teta-wot"')
    await load(page)
    await freshClient(page)
    const read = await page.evaluate(async () => {
      const { client } = globalThis as unknown as InPage
      const descriptions = await client.descriptions()
      return {
        security: [...new Set(Object.values(descriptions).map((td) => td.security))],
        wanted: client.token.wanted.value,
        asked: client.token.asked.value,
      }
    })
    expect(read).toEqual({ security: ['bearer_sc'], wanted: true, asked: 'missing' })
  })

  test('is waited for by a call, which goes on once the browser signs in', async ({
    page,
    service,
  }) => {
    await load(page)
    await freshClient(page)
    await page.evaluate(() => {
      const held = globalThis as unknown as InPage
      held.called = held.client.request(held.client.url('system/properties'))
    })
    await page.waitForFunction(() => (globalThis as unknown as InPage).client.token.waiting === 1)
    const signed = await page.evaluate(
      async ({ wrong, token }) => {
        const { client } = globalThis as unknown as InPage
        const refused = await client.signIn(wrong)
        const keptAfterRefusal = localStorage.getItem('tetera.token')
        const taken = await client.signIn(` ${token}\n`)
        const answer = (await (globalThis as unknown as InPage).called) as { backend?: unknown }
        return {
          refused,
          keptAfterRefusal,
          taken,
          kept: localStorage.getItem('tetera.token'),
          answered: typeof answer.backend,
          waiting: client.token.waiting,
        }
      },
      { wrong: WRONG, token: service.token },
    )
    expect(signed).toEqual({
      refused: 'refused',
      keptAfterRefusal: null,
      taken: 'taken',
      kept: service.token,
      answered: 'object',
      waiting: 0,
    })

    // The next visit gives the token kept at once.
    await load(page)
    await freshClient(page)
    const again = await page.evaluate(async () => {
      const { client } = globalThis as unknown as InPage
      const answer = (await client.request(client.url('system/properties'))) as {
        backend?: unknown
      }
      return { answered: typeof answer.backend, asked: client.token.asked.value }
    })
    expect(again).toEqual({ answered: 'object', asked: undefined })
  })

  test('kept from before, and since changed, is forgotten, and asked for as refused', async ({
    page,
    service,
  }) => {
    expect(service.token).not.toBe('an old token')
    await page.addInitScript(() => localStorage.setItem('tetera.token', 'an old token'))
    await page.goto('/')
    // The app's own client, which gave the old token first: the one the page has.
    await expect
      .poll(() =>
        page.evaluate("import('/src/api/store.ts').then((m) => m.useClient().token.asked.value)"),
      )
      .toBe('refused')
    expect(await page.evaluate(() => localStorage.getItem('tetera.token'))).toBeNull()
  })
})

test('on loopback without a token nothing changes, a token kept from before among it', async ({
  page,
  service,
}) => {
  expect(service.asksForToken).toBe(false)
  await page.addInitScript(() => localStorage.setItem('tetera.token', 'from another microscope'))
  await load(page)
  await freshClient(page)
  const read = await page.evaluate(async () => {
    const { client } = globalThis as unknown as InPage
    const descriptions = await client.descriptions()
    const answer = (await client.request(client.url('system/properties'))) as { backend?: unknown }
    return {
      security: [...new Set(Object.values(descriptions).map((td) => td.security))],
      wanted: client.token.wanted.value,
      asked: client.token.asked.value,
      answered: typeof answer.backend,
    }
  })
  expect(read).toEqual({
    security: ['no_security'],
    wanted: false,
    asked: undefined,
    answered: 'object',
  })
})
