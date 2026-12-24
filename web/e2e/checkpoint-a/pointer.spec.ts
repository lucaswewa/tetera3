// Checkpoint A by pointer (P1.30): the six steps at the top of docs/phases/m1.md, as one person
// takes them with the mouse, from tab to tab, against the server on the simulated stage and camera
// with the sample extensions, `serviceSamples`, through the dev server (e2e/api/service.ts). The
// tabs' own tests are each tab's, with their baselines and axe; this run is the checkpoint's
// script, docs/demos/checkpoint-a.md, as it is written. Each wait is for what the page shows, or
// for what the service says, never for a time.
import {
  CHANGE,
  SIMULATED,
  apart,
  atOrigin,
  axis,
  button,
  ended,
  expect,
  logAtInfo,
  noiseOf,
  part,
  signature,
  stageAt,
  stopped,
  tabLink,
  test,
  changedFrom,
} from './checkpoint.js'
import {
  GREEN_FILE,
  RUN,
  SCAN_RUN,
  USE,
  SCAN_RUN_DOCS,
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

test('Checkpoint A by pointer: from View to a sample’s workflow, steps 1 to 6', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await logAtInfo(service)

  await test.step('1. The app opens on View, with the simulated specimen live', async () => {
    await page.goto('/')
    await viewIsLive(page)
  })

  await test.step('2. On Control, the D-pad moves the stage, the image follows, and the wheel focuses', async () => {
    await tabLink(page, 'Control').click()
    await controlShown(page)
    const field = await noiseOf(page)
    await button(pad(page), 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 100.0', CHANGE)
    await stopped(page, service)
    await changedFrom(page, field.signature, field.noise)
    await button(pad(page), 'Move left').click()
    await atOrigin(page)
    await stopped(page, service)
    // Back where it was, the image is the field it was.
    await expect
      .poll(async () => apart(await signature(page), field.signature), CHANGE)
      .toBeLessThan(Math.max(1, 5 * field.noise))
    const image = await page.locator('.control-tab > .image').boundingBox()
    if (image === null) throw new Error('the Control tab’s live image isn’t shown')
    await page.mouse.move(image.x + image.width / 2, image.y + image.height / 2)
    await page.mouse.wheel(0, -100)
    await expect(axis(page, 'z')).toHaveText('z 5.0', CHANGE)
    await stopped(page, service)
  })

  await test.step('3. A capture appears in the Gallery as a card; it opens, and downloads', async () => {
    await button(part(page, 'Capture'), 'Capture').click()
    const name = await capturedName(page)
    await tabLink(page, 'Gallery').click()
    const kept = await captureCard(page, name)
    const opener = button(kept, `View ${name}`)
    await opener.click()
    const viewer = await captureViewed(page, name)
    await button(viewer, 'Close the viewer').click()
    await expect(viewer).toHaveCount(0)
    await downloaded(
      page,
      () => kept.getByRole('link', { name: 'Picture (JPEG)' }).click(),
      /\.jpe?g$/,
    )
  })

  await test.step('4. In Settings, the theme and the exposure change, and the specimen is swapped', async () => {
    await tabLink(page, 'Settings').click()
    await settingsShown(page)
    await page.getByRole('combobox', { name: 'Theme', exact: true }).click()
    await page.getByRole('option', { name: 'Dark', exact: true }).click()
    await darkTheme(page)

    await sectionLink(page, 'Camera').click()
    const exposure = section(page).getByLabel('Exposure', { exact: true })
    await expect(exposure).toHaveValue('10')
    await exposure.fill('20')
    await exposure.press('Enter')
    await exposureIs(service, 20)

    await sectionLink(page, 'Simulation').click()
    await section(page).getByRole('combobox', { name: 'Sample', exact: true }).click()
    await page.getByRole('option', { name: 'Tissue', exact: true }).click()
    await slideHolds(service, 'tissue')
    const file = section(page).getByLabel('A picture to lay on the slide', { exact: true })
    await file.setInputFiles(GREEN_FILE)
    await button(section(page), 'Lay it on the slide').click()
    await pictureLaid(page, service)
    // The slide taken off the stage, so the camera sees the light alone, and put back.
    await button(section(page), 'Remove sample').click()
    await expect(button(section(page), 'Load sample')).toBeVisible(CHANGE)
    await slideHolds(service, 'image', false)
    await button(section(page), 'Load sample').click()
    await expect(button(section(page), 'Remove sample')).toBeVisible(CHANGE)
    await slideHolds(service, 'image')

    // Camera opens where Simulation was scrolled to, its small live image above the view, which
    // waits until it is on screen: scrolled back up, as a person would (P1.28's, in the notes).
    await sectionLink(page, 'Camera').click()
    await section(page).hover()
    await page.mouse.wheel(0, -2_000)
    await seesTheGreenPicture(page)
  })

  await test.step('5. Logging shows what was done; About shows the build, the GPU and the backend', async () => {
    await tabLink(page, 'Logging').click()
    await loggingShown(page)
    await logGroup(page, 'capture.run').locator('summary').click()
    await captureLogged(page)
    await tabLink(page, 'About').click()
    await aboutShown(page, service)
  })

  await test.step('6. A sample extension’s workflow runs from its Thing, and its card is in the Gallery', async () => {
    // The service's API page, from About, in a new tab; then the spiral scan's run, at its address.
    const opening = page.waitForEvent('popup')
    await page.getByRole('link', { name: 'The service’s API (opens in a new tab)' }).click()
    const docs = await opening
    await docs.goto(new URL(SCAN_RUN_DOCS, docs.url()).href)
    const run = docs.locator('#operations-default-start_action_api_v1_spiral_scan_run_post')
    await button(run, 'Try it out').click()
    await run.locator('textarea.body-param__text').fill(JSON.stringify(SCAN_RUN, null, 2))
    await button(run, 'Execute').click()
    const answer = run.locator('.live-responses-table tbody')
    await expect(answer.locator('.response-col_status')).toHaveText('201', CHANGE)
    const said = (await answer.locator('.response-col_description').textContent()) ?? ''
    const id = /"id": "([0-9a-f-]{36})"/.exec(said)?.[1]
    expect(id, said).toBeDefined()
    const record = await ended(service, { id: id ?? '', status: 'pending' })
    expect(record.output).toMatchObject({ state: 'succeeded' })
    await docs.close()

    await page.bringToFront()
    await tabLink(page, 'Gallery').click()
    const { scan, name } = await scanCardShown(page)
    await button(scan, `View ${name}`).click()
    const viewer = await scanViewed(page, name)
    await button(viewer, 'Play the frames').click()
    await expect(viewer.getByText('Frame 3 of 3', { exact: true })).toBeVisible(CHANGE)
    await button(viewer, 'Pause').click()
    await button(viewer, 'Close the viewer').click()
    await expect(viewer).toHaveCount(0)
    await downloaded(
      page,
      () => scan.getByRole('link', { name: 'Everything (ZIP)' }).click(),
      /\.zip$/,
    )
    expect(await stageAt(service)).toBe('(0.0, 0.0, 5.0)')
  })
})
