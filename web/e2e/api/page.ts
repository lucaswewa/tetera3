// The page the client's end-to-end tests drive (ADR-0022): the app's, with the harness of
// src/api/e2e.ts loaded from the dev server, as `globalThis.harness`.
import type { Page } from '@playwright/test'

/** A connection in the page, as far as the tests read it. */
interface Connected {
  readonly state: { readonly value: string }
  readonly descriptions: { readonly value: unknown }
  stop(): void
}

/** A client in the page, as far as the tests use it: its calls, and its token (ADR-0033). */
export interface PageClient {
  readonly token: {
    readonly wanted: { readonly value: boolean }
    readonly kept: { readonly value: boolean }
    readonly asked: { readonly value: string | undefined }
    readonly waiting: number
  }
  url(path: string): URL
  descriptions(): Promise<Record<string, { security?: unknown }>>
  request(url: URL): Promise<unknown>
  signIn(token: string): Promise<'taken' | 'refused'>
}

/** What the page holds: the harness, and what a test keeps there. */
export interface InPage {
  harness: {
    connect(): Connected
    pageClient(): PageClient
    showFrames(
      sizes: readonly (readonly [number, number])[],
      chunk?: number,
    ): Promise<[number, number][]>
  }
  connection: Connected
  client: PageClient
  /** A call a test started, and what came of it. */
  called?: Promise<unknown>
  harnessFailed?: string
}

/** Opens the app's page, and loads the harness in it. */
export async function load(page: Page): Promise<void> {
  await page.goto('/')
  await page.addScriptTag({
    content: [
      "import('/src/api/e2e.ts').then(",
      '  (harness) => { globalThis.harness = harness },',
      '  (error) => { globalThis.harnessFailed = String(error) },',
      ')',
    ].join('\n'),
  })
  await page.waitForFunction(() => 'harness' in globalThis || 'harnessFailed' in globalThis)
  const failed = await page.evaluate(() => (globalThis as unknown as InPage).harnessFailed)
  if (failed !== undefined) throw new Error(`the harness didn’t load: ${failed}`)
}
