// Checkpoint D by keyboard alone (P4.10): steps 1 to 5 at the top of docs/phases/m4.md, as
// pointer.spec.ts takes them, with no pointer at all: the rail's tabs by Shift and the arrows,
// each control by Tab, pressed by Enter, each field typed, each choice made by the arrows; the
// viewer zoomed by +, panned by its arrows and made full screen by f; autofocus by `a`. In the
// dark theme, as pointer.spec.ts runs in the light. Each wait is for what the page shows, or for
// what the service says, never for a time: each bound is where the test fails rather than hangs.
import { test } from '../api/service.js'
import { KEYBOARD, USE, WHOLE_RUN } from '../checkpoint-c/harness.js'
import { DEVICES, calibrated, noted, opened } from './harness.js'
import { deepZoom, downloads, histoScan, snakeCancelled, timelapse, type Scanned } from './steps.js'

test.use({ ...USE, serviceDevices: DEVICES })

test('Checkpoint D by keyboard alone: a histo scan stitched, in deep zoom, a snake cancelled and stitched, the downloads, and a timelapse, steps 1 to 5', async ({
  page,
  service,
}) => {
  test.setTimeout(WHOLE_RUN)
  const set = await calibrated(service)
  noted('calibrated', `the set at ${set.exposure} ms, the sensor's offset ${set.black.toFixed(1)}`)
  await opened(page, 'dark')
  let scanned: Scanned | undefined

  await test.step('1. A histo scan, a smart stack at each field of tissue and the glass passed by, stitched', async () => {
    scanned = await histoScan(page, service, KEYBOARD)
  })

  await test.step('2. The stitched image: each tile as the truth puts it, no seam, vignette or dust; in deep zoom', async () => {
    if (scanned === undefined) throw new Error('step 1 made no scan')
    await deepZoom(page, service, KEYBOARD, scanned, set)
  })

  await test.step('3. A 4 × 3 snake cancelled after a few fields, the stage back; stitched from its card', async () => {
    await snakeCancelled(page, service, KEYBOARD)
  })

  await test.step('4. The scan’s ZIP, and the stitched image’s overview', async () => {
    if (scanned === undefined) throw new Error('step 1 made no scan')
    await downloads(page, service, KEYBOARD, scanned)
  })

  await test.step('5. A minute’s timelapse, autofocused at each point against the drift, in the viewer', async () => {
    await timelapse(page, service, KEYBOARD)
  })
})
