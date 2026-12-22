// The MJPEG reader in the browser (ADR-0022): JPEGs drawn and decoded by Chromium itself, read
// from a multipart stream whose boundaries fall within chunks and across them.
import { load, type InPage } from './page.js'
import { expect, test } from './service.js'

test('the MJPEG reader shows each JPEG, decoded by the browser, from a stream cut anywhere', async ({
  page,
}) => {
  await load(page)
  const sizes: [number, number][] = [
    [64, 48],
    [32, 32],
    [80, 20],
    [17, 9],
  ]
  for (const chunk of [1, 7, 64, 100_000]) {
    const shown = await page.evaluate(
      ([all, size]) => (globalThis as unknown as InPage).harness.showFrames(all, size),
      [sizes, chunk] as const,
    )
    expect(shown, `in chunks of ${chunk} bytes`).toEqual(sizes)
  }
})
