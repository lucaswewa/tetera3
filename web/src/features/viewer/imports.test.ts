// OpenSeadragon imported in one module alone (P4.09): the wrapper, `deepZoom.ts`, so that the
// library's ways stay in one place, and the rest of the app reaches it through what that wraps.
// The app's lint has no rule for it, so this test holds it, over every module the app is built
// from.
import { describe, expect, it } from 'vitest'

/** Every module of the app, tests and their helpers aside, by path, as its text. */
const SOURCES = import.meta.glob<string>(
  ['/src/**/*.{ts,vue}', '!/src/**/*.test.ts', '!/src/**/testing.ts'],
  { query: '?raw', import: 'default', eager: true },
)

/** An import of the library: static, dynamic, or a re-export. */
const IMPORTS = /\b(?:from\s*|import\s*\(\s*|import\s+)['"]openseadragon(?:\/[^'"]*)?['"]/

describe('OpenSeadragon', () => {
  it('is imported by the wrapper alone', () => {
    const paths = Object.keys(SOURCES)
    // The glob found the app, the wrapper among it.
    expect(paths.length).toBeGreaterThan(100)
    expect(paths).toContain('/src/features/viewer/deepZoom.ts')
    const importing = Object.entries(SOURCES)
      .filter(([, text]) => IMPORTS.test(text))
      .map(([path]) => path)
    expect(importing).toEqual(['/src/features/viewer/deepZoom.ts'])
  })

  it('is found however it is imported', () => {
    for (const text of [
      "import OpenSeadragon from 'openseadragon'",
      "import type { Viewer } from 'openseadragon'",
      'const library = await import("openseadragon")',
      "export { default } from 'openseadragon'",
      "import 'openseadragon/build/openseadragon/openseadragon.min.js'",
    ]) {
      expect(IMPORTS.test(text), text).toBe(true)
    }
    expect(IMPORTS.test("const name = 'openseadragon-canvas'")).toBe(false)
  })
})
