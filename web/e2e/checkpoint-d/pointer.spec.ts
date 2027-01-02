// Checkpoint D by pointer (P4.10): steps 1 to 5 at the top of docs/phases/m4.md, as one person
// takes them from tab to tab, against the server on the simulated stage, camera and light that
// configs/checkpoint-d.toml names, calibrated by the records configs/checkpoint-d/ keeps and a
// calibration set taken as the run starts, through the dev server (e2e/api/service.ts).
// Everything is clicked, chosen and typed as a person with a pointer does. In the light theme, as
// keyboard.spec.ts runs in the dark. Step 6, on grblHAL's simulator, is grbl.spec.ts. Each wait
// is for what the page shows, or for what the service says, never for a time: each bound is
// where the test fails rather than hangs.
import { test } from '../api/service.js'
import { POINTER, USE, WHOLE_RUN } from '../checkpoint-c/harness.js'
import { DEVICES, calibrated, noted, opened } from './harness.js'
import { deepZoom, downloads, histoScan, snakeCancelled, timelapse, type Scanned } from './steps.js'

test.use({ ...USE, serviceDevices: DEVICES })

test('Checkpoint D by pointer: a histo scan stitched, in deep zoom, a snake cancelled and stitched, the downloads, and a timelapse, steps 1 to 5', async ({
  page,
  service,
}) => {
  test.setTimeout(WHOLE_RUN)
  const set = await calibrated(service)
  noted('calibrated', `the set at ${set.exposure} ms, the sensor's offset ${set.black.toFixed(1)}`)
  await opened(page, 'light')
  let scanned: Scanned | undefined

  await test.step('1. A histo scan, a smart stack at each field of tissue and the glass passed by, stitched', async () => {
    scanned = await histoScan(page, service, POINTER)
  })

  await test.step('2. The stitched image: each tile as the truth puts it, no seam, vignette or dust; in deep zoom', async () => {
    if (scanned === undefined) throw new Error('step 1 made no scan')
    await deepZoom(page, service, POINTER, scanned, set)
  })

  await test.step('3. A 4 × 3 snake cancelled after a few fields, the stage back; stitched from its card', async () => {
    await snakeCancelled(page, service, POINTER)
  })

  await test.step('4. The scan’s ZIP, and the stitched image’s overview', async () => {
    if (scanned === undefined) throw new Error('step 1 made no scan')
    await downloads(page, service, POINTER, scanned)
  })

  await test.step('5. A minute’s timelapse, autofocused at each point against the drift, in the viewer', async () => {
    await timelapse(page, service, POINTER)
  })
})
