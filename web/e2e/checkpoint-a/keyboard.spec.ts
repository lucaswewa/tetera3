// Checkpoint A by keyboard alone (P1.30): the six steps at the top of docs/phases/m1.md, as one
// person takes them with no pointer, from tab to tab, against the server on the simulated stage
// and camera with the sample extensions, `serviceSamples`, through the dev server
// (e2e/api/service.ts). The tabs change by Shift+↓ and Shift+↑; everything else is reached by Tab
// and Shift+Tab, and done by Enter, the arrows, Page Up and the app's own keys. The spiral scan
// runs from its Thing by a request, as the script's PowerShell command makes it. Each wait is for
// what the page shows, or for what the service says, never for a time.
import type { Page } from '@playwright/test'
import {
  CHANGE,
  SIMULATED,
  apart,
  atOrigin,
  axis,
  button,
  changedFrom,
  expect,
  invoke,
  logAtInfo,
  noiseOf,
  part,
  signature,
  stageAt,
  stopped,
  tabTo,
  test,
} from './checkpoint.js'
import {
  GREEN_FILE,
  RUN,
  SCAN_RUN,
  USE,
  aboutShown,
  captureCard,
  captureLogged,
  captureViewed,
  capturedName,
  controlShown,
  darkTheme,
  downloaded,
  exposureIs,
  logGroup,
  loggingShown,
  pad,
  pictureLaid,
  scanCardShown,
  scanViewed,
  section,
  sectionLink,
  seesTheGreenPicture,
  settingsShown,
  slideHolds,
  viewIsLive,
} from './steps.js'

test.use({ ...USE, serviceDevices: SIMULATED, serviceSamples: true })

/** Moves `count` tabs down the rail, or up it, by the shell's keys: Shift+↓ and Shift+↑. */
async function tabs(page: Page, count: number, up = false) {
  for (let moved = 0; moved < count; moved += 1) {
    await page.keyboard.press(up ? 'Shift+ArrowUp' : 'Shift+ArrowDown')
  }
}

/**
 * Chooses `option` in the select that has the focus: opened by Enter, then the arrows. The list
 * takes the keys once it has the focus, which is when it highlights an option, and it moves its
 * highlight after each key: each is waited for, so that no key is lost or runs past the option.
 */
async function choose(page: Page, option: string) {
  await page.keyboard.press('Enter')
  const list = page.getByRole('listbox')
  await expect(list).toBeVisible()
  const wanted = list.getByRole('option', { name: option, exact: true })
  // The text of the one option highlighted, or undefined while none is, or more than one.
  const highlighted = async () => {
    const texts = await list.locator('[role="option"][data-highlighted]').allTextContents()
    return texts.length === 1 ? texts[0]?.replace(/\s+/g, ' ').trim() : undefined
  }
  await expect.poll(highlighted).toBeDefined()
  for (let moved = 0; moved < 10; moved += 1) {
    if ((await wanted.getAttribute('data-highlighted')) !== null) break
    const before = await highlighted()
    await page.keyboard.press('ArrowDown')
    await expect
      .poll(async () => {
        const now = await highlighted()
        return now !== undefined && now !== before
      })
      .toBe(true)
  }
  await expect(wanted).toHaveAttribute('data-highlighted')
  await page.keyboard.press('Enter')
  await expect(list).toBeHidden()
}

test('Checkpoint A by keyboard alone: from View to a sample’s workflow, steps 1 to 6', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await logAtInfo(service)

  await test.step('1. The app opens on View, with the simulated specimen live', async () => {
    await page.goto('/')
    await viewIsLive(page)
  })

  await test.step('2. On Control, the arrow keys and the D-pad move the stage, the image follows, and Page Up focuses', async () => {
    await tabs(page, 1)
    await controlShown(page)
    const field = await noiseOf(page)
    await page.keyboard.press('ArrowRight')
    await expect(axis(page, 'x')).toHaveText('x 100.0', CHANGE)
    await stopped(page, service)
    await changedFrom(page, field.signature, field.noise)
    await page.keyboard.press('ArrowLeft')
    await atOrigin(page)
    await stopped(page, service)
    // Back where it was, the image is the field it was.
    await expect
      .poll(async () => apart(await signature(page), field.signature), CHANGE)
      .toBeLessThan(Math.max(1, 5 * field.noise))
    // The D-pad, reached by Tab: a step for each Enter.
    await tabTo(page, button(pad(page), 'Move down'))
    await page.keyboard.press('Enter')
    await expect(axis(page, 'y')).toHaveText('y 100.0', CHANGE)
    await stopped(page, service)
    await page.keyboard.press('ArrowUp')
    await expect(axis(page, 'y')).toHaveText('y 0.0', CHANGE)
    await stopped(page, service)
    await page.keyboard.press('PageUp')
    await expect(axis(page, 'z')).toHaveText('z 5.0', CHANGE)
    await stopped(page, service)
  })

  await test.step('3. A capture appears in the Gallery as a card; it opens, and downloads', async () => {
    await tabTo(page, button(part(page, 'Capture'), 'Capture'))
    await page.keyboard.press('Enter')
    const name = await capturedName(page)
    await tabs(page, 3)
    const kept = await captureCard(page, name)
    const opener = button(kept, `View ${name}`)
    await tabTo(page, opener)
    await page.keyboard.press('Enter')
    const viewer = await captureViewed(page, name)
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
    await expect(opener).toBeFocused()
    await tabTo(page, kept.getByRole('link', { name: 'Picture (JPEG)' }))
    await downloaded(page, () => page.keyboard.press('Enter'), /\.jpe?g$/)
  })

  await test.step('4. In Settings, the theme and the exposure change, and the specimen is swapped', async () => {
    await tabs(page, 2)
    await settingsShown(page)
    await tabTo(page, page.getByRole('combobox', { name: 'Theme', exact: true }))
    await choose(page, 'Dark')
    await darkTheme(page)

    await tabTo(page, sectionLink(page, 'Simulation'), { back: true })
    await page.keyboard.press('Enter')
    await tabTo(page, section(page).getByRole('combobox', { name: 'Sample', exact: true }))
    await choose(page, 'Tissue')
    await slideHolds(service, 'tissue')
    // The picture's chooser, above the panel, by Shift+Tab; then laid.
    const picture = section(page).getByLabel('A picture to lay on the slide', { exact: true })
    await tabTo(page, picture, { back: true })
    // Waiting for the chooser asks Chromium to intercept it, by a DevTools command. A key sent
    // straight after can reach a busy page before it, and the chooser opens unseen: `gate pr`
    // once timed out so. The focus is read in the page between them, by a command queued behind
    // the interception's, so the key goes only once the interception is in place.
    const choosing = page.waitForEvent('filechooser')
    await expect(picture).toBeFocused()
    await page.keyboard.press('Enter')
    await (await choosing).setFiles(GREEN_FILE)
    await tabTo(page, button(section(page), 'Lay it on the slide'))
    await page.keyboard.press('Enter')
    await pictureLaid(page, service)
    // The slide taken off the stage, so the camera sees the light alone, and put back.
    await tabTo(page, button(section(page), 'Remove sample'))
    await page.keyboard.press('Enter')
    await slideHolds(service, 'image', false)
    const load = button(section(page), 'Load sample')
    await expect(load).toBeVisible(CHANGE)
    await tabTo(page, load)
    await page.keyboard.press('Enter')
    await slideHolds(service, 'image')
    await expect(button(section(page), 'Remove sample')).toBeVisible(CHANGE)

    // Back up the section to its pane, passing its top, then Camera.
    await tabTo(page, sectionLink(page, 'Camera'), { back: true })
    await page.keyboard.press('Enter')
    const exposure = section(page).getByLabel('Exposure', { exact: true })
    await tabTo(page, exposure)
    await expect(exposure).toHaveValue('10')
    await page.keyboard.press('Control+A')
    await page.keyboard.type('20')
    await page.keyboard.press('Enter')
    await exposureIs(service, 20)
    await seesTheGreenPicture(page)
  })

  await test.step('5. Logging shows what was done; About shows the build, the GPU and the backend', async () => {
    // Out of the field, whose keys are its own, to the pane; then the next tab.
    await tabTo(page, sectionLink(page, 'Camera'), { back: true })
    await tabs(page, 1)
    await loggingShown(page)
    await tabTo(page, logGroup(page, 'capture.run').locator('summary'))
    await page.keyboard.press('Enter')
    await captureLogged(page)
    await tabs(page, 1)
    await aboutShown(page, service)
  })

  await test.step('6. A sample extension’s workflow runs from its Thing, and its card is in the Gallery', async () => {
    // As the script's `Invoke-RestMethod` runs it: the Thing's action, `run`.
    const record = await invoke(service, 'spiral_scan', 'run', SCAN_RUN)
    expect(record.output).toMatchObject({ state: 'succeeded' })
    await tabs(page, 4, true)
    const { scan, name } = await scanCardShown(page)
    await tabTo(page, button(scan, `View ${name}`))
    await page.keyboard.press('Enter')
    const viewer = await scanViewed(page, name)
    await page.keyboard.press('.')
    await expect(viewer.getByText('Frame 2 of 3', { exact: true })).toBeVisible(CHANGE)
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
    await tabTo(page, scan.getByRole('link', { name: 'Everything (ZIP)' }))
    await downloaded(page, () => page.keyboard.press('Enter'), /\.zip$/)
    expect(await stageAt(service)).toBe('(0.0, 0.0, 5.0)')
  })
})
