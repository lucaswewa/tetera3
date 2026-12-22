// The shell in a browser (P1.11): every tab reached by pointer, by Shift+↓ and Shift+↑, and by Tab
// and Enter; the skip button; the `?` dialog; the theme's switch, kept between visits; the narrow
// window's warning and the connection's banner. Then the shell's baselines in both themes, kept to
// the shell: each tab's view and the status indicator's place masked, and the dialog drawn with the
// shell's own shortcuts alone, as the feature phases fill the one and add to the other. And axe on
// every route, the banner, the narrow window and the dialog, in both themes.
import { fileURLToPath } from 'node:url'
import AxeBuilder from '@axe-core/playwright'
import { expect, test, type Page } from '@playwright/test'

/** The tabs, by id and label, in the rail's order. */
const TABS = [
  ['view', 'View'],
  ['control', 'Control'],
  ['slide-scan', 'Slide Scan'],
  ['sequence', 'Sequence'],
  ['gallery', 'Gallery'],
  ['workspace', 'Workspace'],
  ['settings', 'Settings'],
  ['logging', 'Logging'],
  ['about', 'About'],
  ['power', 'Power'],
] as const

type Look = { theme: 'light' | 'dark'; accent: string }

test.use({ viewport: { width: 1280, height: 800 } })

const rail = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })
const link = (page: Page, label: string) =>
  rail(page).getByRole('link', { name: label, exact: true })

/** The app at `#/<route>` in `look`, kept before it starts, once the rail shows the tab. */
async function open(page: Page, route: string, look?: Look) {
  if (look !== undefined) {
    await page.addInitScript(
      (kept) => localStorage.setItem('tetera.look', kept),
      JSON.stringify(look),
    )
  }
  await page.goto(`/#/${route}`)
  await shown(page, TABS.find(([id]) => id === route)?.[1] ?? 'View')
}

/** The tab `label` shown: chosen in the rail, named in the window's title and the main's. */
async function shown(page: Page, label: string) {
  await expect(link(page, label)).toHaveAttribute('aria-current', 'page')
  await expect(rail(page).locator('[aria-current="page"]')).toHaveCount(1)
  await expect(page.getByRole('main', { name: label })).toBeVisible()
  await expect(page).toHaveTitle(`${label} – Tetera`)
}

/** The connection's state set as P1.10's client will set it, through the shell's own module. */
async function connection(page: Page, state: 'connected' | 'reconnecting' | 'lost') {
  await page.evaluate(
    `import('/src/app/connection.ts').then((m) => { m.unwired.value = '${state}' })`,
  )
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** What other phases fill: each tab's view, and the status indicator's place. */
const theirs = (page: Page) => [page.locator('main .view'), page.locator('[data-place="status"]')]

/**
 * The stylesheet applied while the dialog's screenshot is taken: every shortcut but the shell's own
 * hidden, so that the dialog is drawn as if the shell's were all there were.
 */
const OWN_ALONE = fileURLToPath(new URL('own-shortcuts.css', import.meta.url))

/**
 * The shell's own shortcuts, under their groups, as a screen reader hears them. Others may be
 * listed among them, as the template's lists are matched in part.
 */
const OWN_LISTED = `
  - heading "Tabs" [level=3]
  - term: Shift Down arrow
  - definition: The next tab
  - term: Shift Up arrow
  - definition: The tab before
  - heading "Help" [level=3]
  - term: Question mark
  - definition: These shortcuts
`

test.describe('every tab is reached', () => {
  test('by pointer, from the rail', async ({ page }) => {
    await open(page, 'view')
    for (const [id, label] of [...TABS.slice(1), TABS[0]]) {
      await link(page, label).click()
      await expect(page).toHaveURL(new RegExp(`#/${id}$`))
      await shown(page, label)
    }
  })

  test('by Shift+↓ through all of them, and by Shift+↑ round the ends', async ({ page }) => {
    await open(page, 'view')
    for (const [id, label] of [...TABS.slice(1), TABS[0]]) {
      await page.keyboard.press('Shift+ArrowDown')
      await expect(page).toHaveURL(new RegExp(`#/${id}$`))
      await shown(page, label)
    }
    await page.keyboard.press('Shift+ArrowUp')
    await shown(page, 'Power')
    await page.keyboard.press('Shift+ArrowUp')
    await shown(page, 'About')
  })

  test('by Tab and Enter, along the rail, the focus staying on the tab chosen', async ({
    page,
  }) => {
    await open(page, 'view')
    await page.keyboard.press('Tab')
    await expect(page.getByRole('button', { name: 'Skip to the tab' })).toBeFocused()
    for (const [id, label] of TABS) {
      await page.keyboard.press('Tab')
      await expect(link(page, label)).toBeFocused()
      await page.keyboard.press('Enter')
      await expect(page).toHaveURL(new RegExp(`#/${id}$`))
      await shown(page, label)
      await expect(link(page, label)).toBeFocused()
    }
    await page.keyboard.press('Tab')
    await expect(page.getByRole('button', { name: 'Use the dark theme' })).toBeFocused()
  })
})

test('Shift+↓ on the rail takes the focus to the next tab', async ({ page }) => {
  await open(page, 'gallery')
  await link(page, 'Gallery').focus()
  await page.keyboard.press('Shift+ArrowDown')
  await shown(page, 'Workspace')
  await expect(link(page, 'Workspace')).toBeFocused()
})

test('the skip button, first for Tab, takes the focus past the rail to the tab', async ({
  page,
}) => {
  await open(page, 'control')
  // Opening the app leaves the focus where the browser put it, so that Tab starts at the top.
  await expect.poll(() => page.evaluate('document.activeElement?.tagName')).toBe('BODY')
  await page.keyboard.press('Tab')
  const skip = page.getByRole('button', { name: 'Skip to the tab' })
  await expect(skip).toBeFocused()
  await expect(skip).toBeInViewport()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('main', { name: 'Control' })).toBeFocused()
})

test('? opens the shortcuts, which keep the focus, and Escape gives it back', async ({ page }) => {
  await open(page, 'workspace')
  await link(page, 'Workspace').focus()
  await page.keyboard.press('?')
  const dialog = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused()
  await expect(dialog).toMatchAriaSnapshot(OWN_LISTED)
  // The dialog has the keyboard: the tabs don't change behind it. Its modal hides the rail from
  // the page's roles, so the rail is read once the dialog has gone.
  await page.keyboard.press('Shift+ArrowDown')
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await shown(page, 'Workspace')
  await expect(link(page, 'Workspace')).toBeFocused()
})

test('the theme’s switch turns the scheme over, and it is kept between visits', async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await open(page, 'view')
  const html = page.locator('html')
  await expect(html).not.toHaveAttribute('data-theme', /./)
  await page.getByRole('button', { name: 'Use the dark theme' }).click()
  await expect(html).toHaveAttribute('data-theme', 'dark')
  await page.reload()
  await shown(page, 'View')
  await expect(html).toHaveAttribute('data-theme', 'dark')
  await page.getByRole('button', { name: 'Use the light theme' }).click()
  await expect(html).toHaveAttribute('data-theme', 'light')
  await page.reload()
  await expect(page.getByRole('button', { name: 'Use the dark theme' })).toBeVisible()
  await expect(html).toHaveAttribute('data-theme', 'light')
})

test('the theme’s switch turns over the computer’s scheme when none is chosen', async ({
  page,
}) => {
  await page.emulateMedia({ colorScheme: 'dark' })
  await open(page, 'view')
  await page.getByRole('button', { name: 'Use the light theme' }).click()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
})

test('a narrow window is warned of, and a wide one isn’t', async ({ page }) => {
  await open(page, 'view')
  const note = page.getByRole('note')
  await expect(note).toBeHidden()
  await page.setViewportSize({ width: 899, height: 700 })
  await expect(note).toBeVisible()
  await expect(note).toContainText('This window is too narrow')
  await page.setViewportSize({ width: 900, height: 700 })
  await expect(note).toBeHidden()
})

test('the banner says when the microscope doesn’t answer, and goes when it does', async ({
  page,
}) => {
  await open(page, 'control')
  const alert = page.getByRole('main').getByRole('alert')
  await expect(alert).toHaveCount(0)
  await connection(page, 'reconnecting')
  await expect(alert).toContainText('Reconnecting to the microscope…')
  await connection(page, 'lost')
  await expect(alert).toContainText('Lost the connection to the microscope')
  await expect(page.getByRole('heading', { level: 1, name: 'Control' })).toBeVisible()
  await connection(page, 'connected')
  await expect(alert).toHaveCount(0)
})

test('every tab fits the rail at OpenFlexure’s 1280 × 800, and a short window scrolls it', async ({
  page,
}) => {
  await open(page, 'view')
  const tabs = rail(page).locator('.tabs')
  const fits = () => tabs.evaluate((e) => e.scrollHeight <= e.clientHeight)
  expect(await fits()).toBe(true)
  await page.setViewportSize({ width: 1280, height: 600 })
  await expect.poll(fits).toBe(false)
  // The theme's switch and the status indicator's place stay at the foot.
  await expect(page.getByRole('button', { name: 'Use the dark theme' })).toBeInViewport()
  await link(page, 'Power').focus()
  await expect(link(page, 'Power')).toBeInViewport()
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    const look: Look = { theme, accent: 'magenta' }

    test('the shell looks as its baseline, and axe finds nothing', async ({ page }) => {
      await open(page, 'workspace', look)
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      await page.mouse.move(1279, 799)
      await expect(page).toHaveScreenshot(`shell-${theme}.png`, { mask: theirs(page) })
      await axe(page)
    })

    test('the banner looks as its baselines, and axe finds nothing', async ({ page }) => {
      await open(page, 'workspace', look)
      await page.mouse.move(1279, 799)
      for (const state of ['reconnecting', 'lost'] as const) {
        await connection(page, state)
        await expect(page.locator(`.connection-banner[data-state="${state}"]`)).toBeVisible()
        await expect(page).toHaveScreenshot(`banner-${state}-${theme}.png`, { mask: theirs(page) })
        await axe(page)
      }
    })

    test('the narrow window looks as its baseline, and axe finds nothing', async ({ page }) => {
      await page.setViewportSize({ width: 800, height: 600 })
      await open(page, 'workspace', look)
      await expect(page.getByRole('note')).toBeVisible()
      await page.mouse.move(799, 599)
      await expect(page).toHaveScreenshot(`narrow-${theme}.png`, { mask: theirs(page) })
      await axe(page)
    })

    test('the shortcuts’ dialog looks as its baseline, and axe finds nothing', async ({ page }) => {
      await open(page, 'workspace', look)
      await page.keyboard.press('?')
      const dialog = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
      await expect(dialog.getByRole('button', { name: 'Close' })).toBeFocused()
      await expect(dialog).toMatchAriaSnapshot(OWN_LISTED)
      await expect(dialog).toHaveScreenshot(`shortcuts-${theme}.png`, { stylePath: OWN_ALONE })
      await axe(page)
    })

    test('axe finds nothing on any tab', async ({ page }) => {
      await open(page, 'view', look)
      for (const [id, label] of TABS) {
        await page.goto(`/#/${id}`)
        await shown(page, label)
        await axe(page)
      }
    })
  })
}
