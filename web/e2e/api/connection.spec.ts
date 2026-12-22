// The client's connection end to end (ADR-0022): in Chromium, through the dev server, to a
// service of the test's own, which stops, and starts again.
import { load, type InPage } from './page.js'
import { UNPREFIXED, expect, test } from './service.js'

test('the client is connected; reconnecting, then lost, while the service is away; and connected once it is back', async ({
  page,
  service,
}) => {
  test.skip(!service.prefixed, UNPREFIXED)
  // Lost comes 5 s after the last contact, and contact is tried again up to 4 s apart.
  test.slow()
  await load(page)
  await page.evaluate(() => {
    const inPage = globalThis as unknown as InPage
    inPage.connection = inPage.harness.connect()
  })
  // Each state is waited for, and a failure names the one that never came, and the last seen.
  const reaches = (state: string) =>
    expect
      .poll(() => page.evaluate(() => (globalThis as unknown as InPage).connection.state.value), {
        message: `the connection reaches ${state}`,
        intervals: [50, 100, 250],
        timeout: 25_000,
      })
      .toBe(state)

  await reaches('connected')
  const descriptions = await page.evaluate(
    () => (globalThis as unknown as InPage).connection.descriptions.value,
  )
  expect(descriptions).toEqual(expect.any(Object))

  await service.stop()
  await reaches('reconnecting')
  await reaches('lost')

  await service.restart()
  await reaches('connected')
})
