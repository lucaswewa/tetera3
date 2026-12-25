// What the gallery's dialog and select's list leave once closed (ADR-0007): the page's nodes and
// listeners, counted after a collection as P1.30's soak counts them, come back after each of twenty
// openings to within a little of their count after the first. reka-ui 2.12's dialog kept every one
// it had closed, and its select kept every list: its layers' reading of what is open over what
// stays in Vue's reactivity, keyed by each closed element (P0.03's notes, after P1.30). A list
// chosen from by the pointer, and a tooltip pressed while shown, are kept so still: the last two
// tests hold that, until reka-ui lets them go.
import { expect, test, type CDPSession, type Page } from '@playwright/test'

/** How many times each opens. */
const TIMES = 20

/**
 * How far a count may come back above the first: less than one closed dialog, 21 nodes and 4 or
 * 5 listeners, or one list, 53 and 34. In the runs that set it, each came back to the first exactly.
 */
const MARGIN = { nodes: 20, listeners: 4 }

interface Count {
  readonly nodes: number
  readonly listeners: number
}

/** The page's nodes and listeners, once what it queued as the last closed has run. */
async function counted(page: Page, cdp: CDPSession): Promise<Count> {
  // reka-ui's focus scope lets go of what closed in a task it queues as it closes, after the
  // focus has gone back: counted before it runs, the last closed is still there.
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve)))
  await cdp.send('HeapProfiler.collectGarbage')
  const { metrics } = await cdp.send('Performance.getMetrics')
  const metric = (name: string) => metrics.find((one) => one.name === name)?.value ?? Number.NaN
  return { nodes: metric('Nodes'), listeners: metric('JSEventListeners') }
}

test.describe.configure({ timeout: 120_000 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('tetera.look', '{"theme":"light"}'))
  await page.goto('/#/dev/gallery')
  // A first load under other sessions' builds may be slow: the page is waited for, not timed.
  await expect(page.getByRole('heading', { name: 'Component gallery' })).toBeVisible({
    timeout: 30_000,
  })
  // Vue's development build holds what mounts and unmounts for its devtools for its first three
  // seconds, until it gives up on them: counted before then, everything looks kept.
  await page.waitForFunction('window.__VUE_DEVTOOLS_HOOK_REPLAY__ === null', undefined, {
    timeout: 30_000,
  })
})

/** `once` done TIMES times, each count after the first held to the first. */
async function leavesNothing(page: Page, once: () => Promise<void>) {
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('Performance.enable')
  await once()
  const first = await counted(page, cdp)
  const seen: Count[] = []
  for (let time = 1; time < TIMES; time++) {
    await once()
    seen.push(await counted(page, cdp))
  }
  const said = (count: Count) => `${count.nodes}/${count.listeners}`
  expect(
    seen.filter(
      (count) =>
        count.nodes - first.nodes > MARGIN.nodes ||
        count.listeners - first.listeners > MARGIN.listeners,
    ),
    `nodes/listeners after the first: ${said(first)}; after the rest: ${seen.map(said).join(' ')}`,
  ).toEqual([])
}

test('a dialog opened and closed by the pointer leaves nothing', async ({ page }) => {
  const opener = page.getByRole('button', { name: 'Move home…' })
  const dialog = page.getByRole('dialog', { name: 'Move home?' })
  await leavesNothing(page, async () => {
    await opener.click()
    await dialog.getByRole('button', { name: 'Cancel' }).click()
    await expect(dialog).toHaveCount(0)
    await expect(opener).toBeFocused()
  })
})

test('a dialog opened and closed by the keyboard leaves nothing', async ({ page }) => {
  const opener = page.getByRole('button', { name: 'Move home…' })
  const dialog = page.getByRole('dialog', { name: 'Move home?' })
  await opener.focus()
  await leavesNothing(page, async () => {
    await page.keyboard.press('Enter')
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()
    await page.keyboard.press('Escape')
    await expect(dialog).toHaveCount(0)
    await expect(opener).toBeFocused()
  })
})

test('a dialog closed by a press beside it leaves nothing', async ({ page }) => {
  const opener = page.getByRole('button', { name: 'Move home…' })
  const dialog = page.getByRole('dialog', { name: 'Move home?' })
  await leavesNothing(page, async () => {
    await opener.click()
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()
    await page.mouse.click(4, 4)
    await expect(dialog).toHaveCount(0)
    await expect(opener).toBeFocused()
  })
})

test("a select's list opened and closed by the keyboard leaves nothing", async ({ page }) => {
  const select = page.getByRole('combobox', { name: 'Objective' })
  await select.focus()
  await leavesNothing(page, async () => {
    await page.keyboard.press('Enter')
    await expect(page.getByRole('listbox').getByRole('option')).toHaveCount(3)
    await page.keyboard.press('Escape')
    await expect(page.getByRole('listbox')).toHaveCount(0)
    await expect(select).toBeFocused()
  })
})

test("a select's list chosen from by the pointer leaves nothing", async ({ page }) => {
  // Not yet: reka-ui 2.12 keeps a list pressed while open, as it keeps a tooltip.
  test.fail()
  const select = page.getByRole('combobox', { name: 'Objective' })
  let choice = 0
  await leavesNothing(page, async () => {
    await select.click()
    const name = ['4× objective', '10× objective'][choice++ % 2] ?? ''
    await page.getByRole('listbox').getByRole('option', { name }).click()
    await expect(page.getByRole('listbox')).toHaveCount(0)
    await expect(select).toHaveText(name)
  })
})

test('a tooltip pressed while shown leaves nothing', async ({ page }) => {
  // Not yet: reka-ui 2.12 keeps a tooltip pressed while shown, as it keeps a select's list.
  test.fail()
  const home = page.getByRole('button', { name: 'Home', exact: true })
  await leavesNothing(page, async () => {
    await home.hover()
    await expect(page.getByRole('tooltip')).toHaveCount(1)
    await home.click()
    await expect(page.getByRole('tooltip')).toHaveCount(0)
    await page.mouse.move(2, 2)
  })
})
