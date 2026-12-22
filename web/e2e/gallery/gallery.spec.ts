// The component gallery in a browser (ADR-0007): its baselines and axe in both themes, with a
// dialog and a select's list open too; what only a browser does, its keys and its focus; and the
// kept theme applied before the app starts.
import AxeBuilder from '@axe-core/playwright'
import { expect, test, type Page } from '@playwright/test'

async function open(page: Page, look: object) {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify(look),
  )
  await page.goto('/#/dev/gallery')
  await expect(page.getByRole('heading', { name: 'Component gallery' })).toBeVisible()
}

/** What axe finds: on the page, or only in `within`, for what opens over the page and hides the
 * rest from a screen reader, as a select's list does, so the page has nothing to be judged by. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test.beforeEach(({ page }) => open(page, { theme, accent: 'magenta' }))

    test('the gallery looks as its baseline, and axe finds nothing', async ({ page }) => {
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      await expect(page).toHaveScreenshot(`gallery-${theme}.png`, { fullPage: true })
      await axe(page)
    })

    test('a dialog takes the focus and keeps it, and gives it back', async ({ page }) => {
      const opener = page.getByRole('button', { name: 'Move home…' })
      await opener.click()
      const dialog = page.getByRole('dialog', { name: 'Move home?' })
      await expect(dialog).toBeVisible()
      await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()
      await page.keyboard.press('Tab')
      await page.keyboard.press('Tab')
      await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused()
      await expect(page).toHaveScreenshot(`dialog-${theme}.png`)
      await axe(page)
      await page.mouse.click(4, 4)
      await expect(dialog).toBeHidden()
      await expect(opener).toBeFocused()
    })

    test("a select's list opens, chooses by its keys, and axe finds nothing", async ({ page }) => {
      const select = page.getByRole('combobox', { name: 'Objective' })
      await select.focus()
      await page.keyboard.press('Enter')
      const list = page.getByRole('listbox')
      await expect(list.getByRole('option')).toHaveCount(3)
      await expect(page).toHaveScreenshot(`select-${theme}.png`)
      await axe(page, '[role="listbox"]')
      await page.keyboard.press('ArrowUp')
      await page.keyboard.press('Enter')
      await expect(list).toBeHidden()
      await expect(select).toHaveText('4× objective')
    })
  })
}

test('tabs move by the arrows, and a tooltip shows for the keyboard', async ({ page }) => {
  await open(page, { theme: 'light' })
  const camera = page.getByRole('tab', { name: 'Camera' })
  await camera.focus()
  await page.keyboard.press('ArrowRight')
  await expect(page.getByRole('tab', { name: 'Stage' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByRole('tabpanel')).toHaveText("The stage's settings.")
  await page.getByRole('button', { name: 'Home', exact: true }).focus()
  await page.keyboard.press('Shift+Tab')
  await page.keyboard.press('Tab')
  // reka-ui keeps a hidden copy of the text inside, for the control to point at.
  await expect(page.locator('.ui-tooltip')).toBeVisible()
  await expect(page.locator('.ui-tooltip')).toContainText('Home')
  await page.keyboard.press('Escape')
  await expect(page.locator('.ui-tooltip')).toBeHidden()
})

test('a read-only select is reached by a press, and its keys open nothing', async ({ page }) => {
  await open(page, { theme: 'light' })
  const select = page.getByRole('combobox', { name: 'Read only' })
  // The next control that takes the focus: the disabled select after it doesn't.
  const next = page.getByRole('switch', { name: 'On', exact: true })
  for (const key of ['Enter', ' ', 'ArrowDown']) {
    await select.click()
    await expect(select, key).toBeFocused()
    await page.keyboard.press(key)
    // An open list would keep the focus from Tab.
    await page.keyboard.press('Tab')
    await expect(next, key).toBeFocused()
  }
  await expect(page.getByRole('listbox')).toHaveCount(0)
})

test('the kept theme is on the page before the app starts', async ({ page }) => {
  await page.addInitScript(() =>
    localStorage.setItem('tetera.look', '{"theme":"dark","accent":"fern"}'),
  )
  // No app at all: what the page's own first lines did is all there is.
  await page.route('**/src/main.ts', (route) => route.abort())
  await page.goto('/')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  await expect(page.locator('html')).toHaveAttribute('data-accent', 'fern')
})
