/**
 * What the panels' end-to-end tests run in the page (web/e2e/server-ui): the fixture's page, its
 * Thing's panel drawn as the app draws one, with the tokens, the base styles and Pinia, against
 * the service the test's cookie names; and a JPEG for the stub's camera, drawn by the browser.
 * The tests' page, `e2e/server-ui/fixture.html`, loads it from the dev server; nothing the app
 * imports imports it, so it isn't in the build.
 */
import { createPinia } from 'pinia'
import { createApp } from 'vue'
import '../theme/tokens.css'
import '../theme/base.css'
import '../ui/layer.css'
import FixturePage from './FixturePage.vue'

/**
 * A JPEG of `width` by `height`, encoded by the browser, as base64: of gradients, its pixels
 * computed, as no colour is written outside the tokens (src/theme/colours.test.ts).
 */
async function drawJpeg(width: number, height: number): Promise<string> {
  const canvas = new OffscreenCanvas(width, height)
  const context = canvas.getContext('2d')
  if (context === null) throw new Error('the page has no 2D canvas')
  const pixels = new Uint8ClampedArray(width * height * 4)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const light = 96 + Math.round((96 * (x + y)) / (width + height))
      pixels.set([light, light + 16, light + 32, 255], (y * width + x) * 4)
    }
  }
  context.putImageData(new ImageData(pixels, width, height), 0, 0)
  const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.9 })
  const bytes = new Uint8Array(await blob.arrayBuffer())
  return btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(''))
}

const app = createApp(FixturePage)
app.use(createPinia())
app.mount('#app')

/** What a test reaches in the page. */
;(globalThis as { serverUi?: unknown }).serverUi = { drawJpeg }
