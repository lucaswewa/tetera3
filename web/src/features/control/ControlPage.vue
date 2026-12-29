<script setup lang="ts">
// The Control tab (P1.26), after microscope's ControlPage.vue: its controls in a pane beside the
// live image, the stage's first, then autofocus, the capture, the camera's and the light's, and
// how far and which way a press moves. While it is shown, the arrow keys and Page Up and Page Down
// jog the stage, `a` autofocuses and `c` captures, and the wheel over the image focuses. A
// double-click on the image brings what it shows there to the middle, through the camera–stage
// mapping (P3.10); where the mapping can't, what is said over the image says why, and offers to
// measure it.
import { LiveImage } from '../live-image'
import Button from '../../ui/Button.vue'
import Notice from '../../ui/Notice.vue'
import AutofocusControl from './AutofocusControl.vue'
import CameraControls from './CameraControls.vue'
import CaptureControl from './CaptureControl.vue'
import LightControls from './LightControls.vue'
import StageControls from './StageControls.vue'
import StepControls from './StepControls.vue'
import { useClickToMove } from './clickToMove'
import { useJog } from './useJog'

const jog = useJog()
const clickToMove = useClickToMove()
const unmoved = clickToMove.unmoved
</script>

<template>
  <section class="control-tab" aria-labelledby="control-tab-title">
    <h1 id="control-tab-title" class="visually-hidden">Control</h1>
    <div class="pane">
      <section class="part" aria-labelledby="control-stage">
        <h2 id="control-stage">Stage</h2>
        <StageControls :jog="jog" />
      </section>
      <section class="part" aria-labelledby="control-focus">
        <h2 id="control-focus">Focus</h2>
        <AutofocusControl />
      </section>
      <section class="part" aria-labelledby="control-capture">
        <h2 id="control-capture">Capture</h2>
        <CaptureControl />
      </section>
      <section class="part" aria-labelledby="control-camera">
        <h2 id="control-camera">Camera</h2>
        <CameraControls />
      </section>
      <section class="part" aria-labelledby="control-light">
        <h2 id="control-light">Light</h2>
        <LightControls />
      </section>
      <section class="part" aria-labelledby="control-steps">
        <h2 id="control-steps">Steps</h2>
        <StepControls />
      </section>
    </div>
    <div class="image" @wheel="jog.onWheel">
      <LiveImage @double-click="clickToMove.moveTo" />
      <Notice
        v-if="unmoved"
        class="unmoved"
        tone="warning"
        :title="unmoved.title"
        live
        dismissible
        @dismiss="clickToMove.dismiss"
      >
        <p>{{ unmoved.message }}</p>
        <Button
          v-if="unmoved.measure"
          class="measure"
          label="Measure the mapping"
          @click="clickToMove.measure"
        />
      </Notice>
    </div>
  </section>
</template>

<style scoped>
.control-tab {
  display: flex;
  block-size: 100%;
  overflow: hidden;
}

.pane {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: var(--space-6);
  inline-size: 22rem;
  max-inline-size: 45%;
  padding: var(--space-4);
  overflow-y: auto;
  border-inline-end: var(--hairline) solid var(--line-hairline);
  background: var(--surface-pane);
}

.part {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

h2 {
  margin: 0;
}

.image {
  position: relative;
  flex: 1;
  min-inline-size: 0;
}

/* What a double-click says, over the top of the image, clear of the frame rate at its foot. */
.unmoved {
  position: absolute;
  inset-block-start: var(--space-3);
  inset-inline: var(--space-3);
  max-inline-size: 28rem;
  margin-inline: auto;
  box-shadow: var(--shadow-float);
}

.measure {
  margin-block-start: var(--space-2);
}
</style>
