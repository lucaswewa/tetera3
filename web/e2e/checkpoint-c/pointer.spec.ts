// Checkpoint C by pointer (P3.11): steps 1 to 4 at the top of docs/phases/m3.md, as one person
// takes them from tab to tab, against the server on the simulated stage, camera and light that
// configs/checkpoint-c.toml names, with the conditions configs/checkpoint-c/ keeps for them,
// through the dev server (e2e/api/service.ts). Everything is clicked, chosen and typed as a person
// with a pointer does; the stacks run from Swagger UI's page, which About opens. In the light
// theme, as keyboard.spec.ts runs in the dark. Step 5, on grblHAL's simulator, is grbl.spec.ts.
// Each wait is for what the page shows, or for what the service says, never for a time: each
// bound is where the test fails rather than hangs.
import { test } from '../api/service.js'
import { DEVICES, POINTER, USE, WHOLE_RUN, conditioned, opening } from './harness.js'
import {
  asConditioned,
  autofocusAndStacks,
  calibratedFromTheWizard,
  doubleClickToMove,
  eachFromSettings,
} from './steps.js'

test.use({ ...USE, serviceDevices: DEVICES })

test('Checkpoint C by pointer: calibrated from the wizard, double-click to move, autofocus and the stacks, and each calibration from Settings, steps 1 to 4', async ({
  page,
  service,
}) => {
  test.setTimeout(WHOLE_RUN)
  await conditioned(service)
  await opening(page, 'light')
  await asConditioned(page, service)

  await test.step('1. Calibrated from the wizard, which opens by itself; the live view even and white', async () => {
    await calibratedFromTheWizard(page, service, POINTER, 'light')
  })

  await test.step('2. A double-click brings a point to the middle, the camera turned on its mount; a capture’s card in the Gallery', async () => {
    await doubleClickToMove(page, service, POINTER)
  })

  await test.step('3. Autofocus from 50 µm out; a z-stack and a smart stack, each to the Gallery', async () => {
    await autofocusAndStacks(page, service, POINTER)
  })

  await test.step('4. Each calibration again from Settings, applied with the user’s word; then the wizard with every task', async () => {
    await eachFromSettings(page, service, POINTER)
  })
})
