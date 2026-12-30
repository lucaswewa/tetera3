// Checkpoint C by keyboard alone (P3.11): steps 1 to 4 at the top of docs/phases/m3.md, as one
// person takes them with no pointer, from tab to tab, against the server on the simulated stage,
// camera and light that configs/checkpoint-c.toml names, with the conditions configs/checkpoint-c/
// keeps for them, through the dev server (e2e/api/service.ts). The tabs change by Shift+↓ and
// Shift+↑; everything else is reached by Tab and done by Enter, the arrows and the app's own keys,
// `a` and `c`. A double-click has no key: the point is brought to the middle by Move to, by the
// move the mapping's record gives, as the double-click makes it. The stacks run from their
// Things by a request, as the script's PowerShell makes it, as the app has no control for them.
// In the dark theme, as pointer.spec.ts runs in the light. Each wait is for what the page shows,
// or for what the service says, never for a time: each bound is where the test fails rather than
// hangs.
import { test } from '../api/service.js'
import { DEVICES, KEYBOARD, USE, WHOLE_RUN, conditioned, opening } from './harness.js'
import {
  asConditioned,
  autofocusAndStacks,
  calibratedFromTheWizard,
  doubleClickToMove,
  eachFromSettings,
} from './steps.js'

test.use({ ...USE, serviceDevices: DEVICES })

test('Checkpoint C by keyboard alone: calibrated from the wizard, a point brought to the middle, autofocus and the stacks, and each calibration from Settings, steps 1 to 4', async ({
  page,
  service,
}) => {
  test.setTimeout(WHOLE_RUN)
  await conditioned(service)
  await opening(page, 'dark')
  await asConditioned(page, service)

  await test.step('1. Calibrated from the wizard, which opens by itself; the live view even and white', async () => {
    await calibratedFromTheWizard(page, service, KEYBOARD, 'dark')
  })

  await test.step('2. A point brought to the middle by Move to, the camera turned on its mount; `c`, and its card in the Gallery', async () => {
    await doubleClickToMove(page, service, KEYBOARD)
  })

  await test.step('3. `a` from 50 µm out; a z-stack and a smart stack, each to the Gallery', async () => {
    await autofocusAndStacks(page, service, KEYBOARD)
  })

  await test.step('4. Each calibration again from Settings, applied with the user’s word; then the wizard with every task', async () => {
    await eachFromSettings(page, service, KEYBOARD)
  })
})
