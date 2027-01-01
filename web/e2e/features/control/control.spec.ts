// The Control tab in a browser (P1.26, P3.10), against the service: tetera-server with the
// simulated stage, camera and light (e2e/api/service.ts), through the dev server.
//
// The stage moves by the D-pad, a step a tap and on while held; by the arrow keys and Page Up and
// Page Down, the same; by the wheel over the live image; to a position typed, Move to's fields
// following the stage however it moves, Enter handing the focus on to Move (P4.12), so that the
// tab's keys act again; and home, once asked. Home is set where it is. The camera's exposure and
// gain are written as they are typed, the exposure shown to the camera's step; the light
// switched and dimmed. A capture is kept, and its picture offered; `c` captures
// too, and Capture keeps the focus by keyboard. The tab's keys are listed in the `?` dialog, and
// move nothing while it is open. Then its look in both themes, the live image masked, and its
// confirmation, with axe finding nothing in either; and so for the alarm of a stage that can't
// home, the simulated stage's capabilities read as one's, and its confirmation to unlock it,
// which runs `home` (P2.28), Unlock keeping the focus by keyboard until the alarm ends. Each wait
// is for what the page shows, or for what the service says, never for a time. Double-click to
// move and autofocus have their own files.
import type { Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'
import { begin, over, reread } from './seed.js'
import {
  DEVICES,
  FIRST_LOAD,
  NO_LIVE_IMAGE,
  axe,
  axis,
  button,
  doing,
  hardLimit,
  moveTo,
  open,
  part,
  read,
  shownAt,
  stopped,
  view,
} from './tab.js'

/** Invokes `action` of `thing` with `input`, straight, and its output once it has completed. */
async function invoke(service: Service, thing: string, action: string, input: unknown) {
  let record = await begin(service, thing, action, input)
  await expect
    .poll(async () => {
      record = await reread(service, record)
      return over(record.status)
    })
    .toBe(true)
  expect(record.status, JSON.stringify(record.error)).toBe('completed')
  return record.output
}

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/** The simulated stage made one that can't home: its capabilities read as such a stage's. */
async function cantHome(page: Page) {
  await page.route(`**${API_PREFIX}/stage/capabilities`, async (route) => {
    const served = await route.fetch()
    const capabilities = (await served.json()) as Record<string, unknown>
    await route.fulfill({ response: served, json: { ...capabilities, home: null } })
  })
}

/** How many captures the Gallery lists, as the service says. */
async function captures(service: Service): Promise<number> {
  const listed = (await invoke(service, 'gallery', 'list_data', {})) as {
    entries: { card: { kind: string } }[]
  }
  return listed.entries.filter((entry) => entry.card.kind === 'capture').length
}

/** The light's level, 0 to 1, as the service says it is set. */
async function levelOf(service: Service): Promise<number | undefined> {
  const light = (await read(service, 'illumination', 'light')) as { level: number }[]
  return light[0]?.level
}

test.describe('the stage', () => {
  test('moves a step for each tap of the D-pad, and on while a button is held', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const pad = page.getByRole('group', { name: 'Move the stage' })
    await button(pad, 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 100.0')
    await button(pad, 'Focus up').click()
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    await button(pad, 'Move up').click()
    await expect(axis(page, 'y')).toHaveText('y \u2212100.0')

    // Held, it moves on past where a step and the first renewal take it, and stops as let go.
    await button(pad, 'Move down').hover()
    await page.mouse.down()
    await expect(doing(page)).toHaveText('Moving…')
    await expect.poll(() => shownAt(page, 'y')).toBeGreaterThanOrEqual(900)
    await page.mouse.up()
    await stopped(page, service)
  })

  test('moves by the arrow keys and Page Up and Down, and on while one is held', async ({
    page,
    service,
  }) => {
    await open(page, service)
    for (const [key, name, shown] of [
      ['ArrowRight', 'x', 'x 100.0'],
      ['ArrowLeft', 'x', 'x 0.0'],
      ['ArrowDown', 'y', 'y 100.0'],
      ['ArrowUp', 'y', 'y 0.0'],
      ['PageUp', 'z', 'z 5.0'],
      ['PageDown', 'z', 'z 0.0'],
    ] as const) {
      await page.keyboard.press(key)
      await expect(axis(page, name)).toHaveText(shown)
      await stopped(page, service)
    }

    await page.keyboard.down('ArrowRight')
    await expect(doing(page)).toHaveText('Moving…')
    await expect.poll(() => shownAt(page, 'x')).toBeGreaterThanOrEqual(1_100)
    await page.keyboard.up('ArrowRight')
    await stopped(page, service)
    const x = await shownAt(page, 'x')
    await page.keyboard.press('PageUp')
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    expect(await shownAt(page, 'x'), 'it stayed where it stopped').toBe(x)
  })

  test('focuses with the wheel over the live image, a step a notch', async ({ page, service }) => {
    await open(page, service)
    const image = await page.locator('.control-tab > .image').boundingBox()
    if (image === null) throw new Error('the live image isn’t shown')
    await page.mouse.move(image.x + image.width / 2, image.y + image.height / 2)
    await page.mouse.wheel(0, -100)
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    await page.mouse.wheel(0, 300)
    await expect(axis(page, 'z')).toHaveText('z \u221210.0')
    await stopped(page, service)
  })

  test('moves to where it is told, sets home there, and moves home once that is confirmed', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await moveTo(page, 'x').fill('1500')
    await moveTo(page, 'y').fill('-2000')
    await moveTo(page, 'z').fill('250')
    await moveTo(page, 'z').press('Enter')
    await expect(axis(page, 'x')).toHaveText('x 1500.0')
    await expect(axis(page, 'y')).toHaveText('y \u22122000.0')
    await expect(axis(page, 'z')).toHaveText('z 250.0')
    await stopped(page, service)

    await button(page, 'Set home').click()
    await expect(axis(page, 'x')).toHaveText('x 0.0')
    await expect(axis(page, 'y')).toHaveText('y 0.0')
    await expect(axis(page, 'z')).toHaveText('z 0.0')
    await expect(moveTo(page, 'x')).toHaveValue('0')

    await button(page, 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 100.0')
    await button(page, 'Move home').click()
    const asked = page.getByRole('dialog', { name: 'Move to (0, 0, 0)?' })
    await expect(asked).toBeVisible()
    await button(asked, 'Cancel').click()
    await expect(asked).toBeHidden()
    await expect(axis(page, 'x')).toHaveText('x 100.0')

    await button(page, 'Move home').click()
    await button(asked, 'Move home').click()
    await expect(axis(page, 'x')).toHaveText('x 0.0')
    await stopped(page, service)
    await expect(page.locator('.control-tab .notice')).toHaveCount(0)
  })

  test('hands the focus on to Move once Enter moves, so that the tab’s keys act again', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await moveTo(page, 'x').fill('300')
    await moveTo(page, 'x').press('Enter')
    await expect(axis(page, 'x')).toHaveText('x 300.0')
    await stopped(page, service)
    await expect(button(page, 'Move')).toBeFocused()
    // A key the tab takes, not typed into the field: a step right.
    await page.keyboard.press('ArrowRight')
    await expect(axis(page, 'x')).toHaveText('x 400.0')
    await stopped(page, service)
    await expect(moveTo(page, 'x')).toHaveValue('400')
  })

  test('keeps Move to’s fields where the stage is, however it moves, but for one being typed in', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await expect(moveTo(page, 'x')).toHaveValue('0')
    await page.keyboard.press('ArrowRight')
    await expect(axis(page, 'x')).toHaveText('x 100.0')
    await expect(moveTo(page, 'x')).toHaveValue('100')
    await button(page, 'Focus up').click()
    await expect(axis(page, 'z')).toHaveText('z 5.0')
    await expect(moveTo(page, 'z')).toHaveValue('5')
    await stopped(page, service)

    // One typed in stays as typed while the stage moves; the others follow it.
    await moveTo(page, 'y').fill('-250')
    await button(page, 'Move right').click()
    await expect(axis(page, 'x')).toHaveText('x 200.0')
    await expect(moveTo(page, 'x')).toHaveValue('200')
    await expect(moveTo(page, 'y')).toHaveValue('-250')
    await moveTo(page, 'y').press('Enter')
    await expect(axis(page, 'y')).toHaveText('y \u2212250.0')
    await stopped(page, service)
    expect(await read(service, 'stage', 'position')).toMatchObject({ x: 200, z: 5 })
    await expect(moveTo(page, 'x')).toHaveValue('200')
    await expect(moveTo(page, 'z')).toHaveValue('5')
  })

  test('lists its keys in the ? dialog, and moves nothing while it is open', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await page.keyboard.press('?')
    const dialog = page.getByRole('dialog', { name: 'Keyboard shortcuts' })
    await expect(dialog).toBeVisible()
    await expect(dialog).toMatchAriaSnapshot(`
      - heading "Stage" [level=3]
      - term: Up arrow
      - definition: Move up; hold to keep moving
      - term: Down arrow
      - definition: Move down; hold to keep moving
      - term: Left arrow
      - definition: Move left; hold to keep moving
      - term: Right arrow
      - definition: Move right; hold to keep moving
      - term: Page Up
      - definition: Focus up; hold to keep moving
      - term: Page Down
      - definition: Focus down; hold to keep moving
      - term: a
      - definition: Autofocus
      - heading "Capture" [level=3]
      - term: c
      - definition: Capture
    `)
    await page.keyboard.press('ArrowRight')
    await page.keyboard.press('Escape')
    await expect(dialog).toBeHidden()
    // A tap now moves it: the one before, under the dialog, never did.
    await page.keyboard.press('ArrowLeft')
    await expect(axis(page, 'x')).toHaveText('x \u2212100.0')
  })
})

test.describe('a stage in alarm', () => {
  test('keeps the focus on Unlock as it is pressed by keyboard, and gives it to Move as the alarm ends', async ({
    page,
    service,
  }) => {
    await cantHome(page)
    await open(page, service)
    await hardLimit(service)
    const stage = part(page, 'Stage')
    const alarm = stage.locator('.notice.warning')
    await expect(alarm).toContainText('it can’t home', FIRST_LOAD)
    await button(alarm, 'Unlock the stage').focus()
    await page.keyboard.press('Enter')
    const asked = page.getByRole('dialog', { name: 'Unlock the stage?' })
    await expect(asked).toBeVisible()
    await button(asked, 'Unlock').focus()
    await page.keyboard.press('Enter')
    await expect(asked).toBeHidden()
    await expect(alarm).toBeHidden(FIRST_LOAD)
    await expect(button(stage, 'Move')).toBeFocused()
    await expect.poll(() => read(service, 'stage', 'state')).toBe('idle')
    // From there, the keyboard goes on through the tab.
    await page.keyboard.press('Tab')
    await expect(button(stage, 'Set home')).toBeFocused()
  })
})

test.describe('the camera and capturing', () => {
  test('writes the exposure and the gain as they are typed, the exposure shown to the camera’s step', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const camera = part(page, 'Camera')
    const exposure = camera.getByLabel('Exposure', { exact: true })
    const gain = camera.getByLabel('Gain', { exact: true })
    await expect(exposure).toHaveValue('10')
    await expect(gain).toHaveValue('1')
    await exposure.fill('20')
    await exposure.press('Enter')
    await expect.poll(() => read(service, 'camera', 'exposure')).toBe(20)
    await gain.fill('2.5')
    await gain.press('Tab')
    await expect.poll(() => read(service, 'camera', 'gain')).toBe(2.5)
    // The camera takes 2.2 ms on its step of 0.01 ms from 0.01, which in floating point is
    // 2.1999999999999997: shown to the step, it is 2.2.
    await exposure.fill('2.2')
    await exposure.press('Enter')
    await expect.poll(() => read(service, 'camera', 'exposure')).toBeCloseTo(2.2, 9)
    await expect(exposure).toHaveValue('2.2')
  })

  test('switches the light off and on, and sets its level, as the service says', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const light = part(page, 'Light')
    const on = light.getByRole('switch', { name: 'On', exact: true })
    const level = light.getByRole('slider', { name: 'Level', exact: true })
    // It starts on, at full.
    await expect(on).toBeChecked(FIRST_LOAD)
    await expect(level).toHaveValue('100')
    await on.click()
    await expect.poll(() => read(service, 'illumination', 'led_on')).toBe(false)
    await expect(on).not.toBeChecked()
    await on.press('Space')
    await expect.poll(() => read(service, 'illumination', 'led_on')).toBe(true)
    await expect(on).toBeChecked()
    await level.focus()
    await page.keyboard.press('Home')
    await expect.poll(() => levelOf(service)).toBe(0)
    await expect(light).toContainText('0 %')
    await page.keyboard.press('PageUp')
    await expect.poll(() => levelOf(service)).toBeGreaterThan(0)
    const kept = Math.round(((await levelOf(service)) ?? 0) * 100)
    await expect(level).toHaveValue(String(kept))
    await expect(light.locator('.notice')).toHaveCount(0)
  })

  test('captures, and offers the picture it kept', async ({ page, service }) => {
    await open(page, service)
    const capture = part(page, 'Capture')
    await button(capture, 'Capture').click()
    const captured = capture.getByRole('status').filter({ hasText: 'Captured' })
    await expect(captured).toContainText('is kept in the Gallery.')
    const picture = captured.getByRole('link', { name: 'Picture (JPEG)' })
    await expect(picture).toHaveAttribute(
      'href',
      /\/api\/v1\/captures\/[0-9a-f-]{36}\/artifacts\/preview\.jpg$/,
    )
    const href = await picture.getAttribute('href')
    const served = await page.request.get(href ?? '')
    expect([served.status(), served.headers()['content-type']]).toEqual([200, 'image/jpeg'])
    await expect(button(capture, 'Capture')).toBeEnabled()
  })

  test('captures by `c`, as Capture does, the capture in the Gallery', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await page.keyboard.press('c')
    const captured = part(page, 'Capture').getByRole('status').filter({ hasText: 'Captured' })
    await expect(captured).toContainText('is kept in the Gallery.')
    const said = await captured.locator('p', { hasText: 'is kept in the Gallery.' }).textContent()
    const name = (said ?? '').replace(' is kept in the Gallery.', '')
    expect(name).not.toBe('The capture')
    await page.getByRole('link', { name: 'Gallery', exact: true }).click()
    await expect(page.getByRole('article', { name, exact: true })).toBeVisible(FIRST_LOAD)
  })

  test('keeps the focus on Capture as it is pressed by keyboard, and as it captures', async ({
    page,
    service,
  }) => {
    await open(page, service)
    const capture = button(part(page, 'Capture'), 'Capture')
    await capture.focus()
    await page.keyboard.press('Enter')
    const captured = part(page, 'Capture').getByRole('status').filter({ hasText: 'Captured' })
    await expect(captured).toContainText('is kept in the Gallery.')
    await expect(capture).toBeFocused()
    await expect(capture).not.toHaveAttribute('aria-disabled', 'true')
    expect(await captures(service)).toBe(1)
    // Again, by Space: a second capture, the focus where it was.
    await page.keyboard.press('Space')
    await expect.poll(() => captures(service)).toBe(2)
    await expect(captured).toContainText('is kept in the Gallery.')
    await expect(capture).toBeFocused()
  })
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in the ${theme} theme`, () => {
    test('the tab looks as its baselines, the live image masked, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await open(page, service, theme)
      await expect(part(page, 'Camera').getByLabel('Exposure', { exact: true })).toHaveValue('10')
      await expect(part(page, 'Light').getByRole('switch', { name: 'On' })).toBeChecked()
      await expect(part(page, 'Focus').getByRole('button', { name: 'Autofocus' })).toBeEnabled()
      await page.mouse.move(0, 0)
      const masked = { mask: [page.locator('.live-image')] }
      await expect(view(page)).toHaveScreenshot(`control-${theme}.png`, masked)
      await axe(page)
      // The pane's end: the light and the steps, below the camera.
      const pane = page.locator('.control-tab .pane')
      await pane.evaluate((element) => {
        const scrolled = element as unknown as { scrollTop: number; scrollHeight: number }
        scrolled.scrollTop = scrolled.scrollHeight
      })
      await expect(part(page, 'Steps')).toBeInViewport()
      await expect(view(page)).toHaveScreenshot(`control-end-${theme}.png`, masked)
    })

    test('its confirmation to move home looks as its baseline, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await open(page, service, theme)
      await button(page, 'Move home').click()
      const asked = page.getByRole('dialog', { name: 'Move to (0, 0, 0)?' })
      await expect(button(asked, 'Move home')).toBeVisible()
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`move-home-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
      await axe(page, '[role="dialog"]')
    })

    test('a stage that can’t home: its alarm and its unlock look as their baselines, and axe finds nothing', async ({
      page,
      service,
    }) => {
      // The simulated stage homes: its capabilities read here as a stage's that doesn't.
      await cantHome(page)
      await open(page, service, theme)
      await hardLimit(service)
      const stage = part(page, 'Stage')
      const alarm = stage.locator('.notice.warning')
      await expect(alarm).toContainText('it can’t home', FIRST_LOAD)
      await expect(button(stage, 'Home the stage')).toHaveCount(0)
      await page.mouse.move(0, 0)
      await expect(alarm).toHaveScreenshot(`unlock-alarm-${theme}.png`)
      await axe(page)
      await button(alarm, 'Unlock the stage').click()
      const asked = page.getByRole('dialog', { name: 'Unlock the stage?' })
      await expect(asked).toContainText('the position it shows may be off')
      await expect(button(asked, 'Unlock')).toBeVisible()
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`unlock-${theme}.png`, { stylePath: NO_LIVE_IMAGE })
      await axe(page, '[role="dialog"]')
      // Confirmed, it runs the stage's `home`, which ends the alarm.
      await button(asked, 'Unlock').click()
      await expect(asked).toBeHidden()
      await expect(alarm).toBeHidden(FIRST_LOAD)
      await expect.poll(() => read(service, 'stage', 'state')).toBe('idle')
    })
  })
}
