<script setup lang="ts">
// The Control tab (P1.26), after microscope's ControlPage.vue: its controls in a pane beside the
// live image, the stage's first, then the capture, the camera's and the light's, and how far and
// which way a press moves. While it is shown, the arrow keys and Page Up and Page Down jog the
// stage, and the wheel over the image focuses.
import { LiveImage } from '../live-image'
import CameraControls from './CameraControls.vue'
import CaptureControl from './CaptureControl.vue'
import LightControls from './LightControls.vue'
import StageControls from './StageControls.vue'
import StepControls from './StepControls.vue'
import { useJog } from './useJog'

const jog = useJog()
</script>

<template>
  <section class="control-tab" aria-labelledby="control-tab-title">
    <h1 id="control-tab-title" class="visually-hidden">Control</h1>
    <div class="pane">
      <section class="part" aria-labelledby="control-stage">
        <h2 id="control-stage">Stage</h2>
        <StageControls :jog="jog" />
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
      <LiveImage />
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
</style>
