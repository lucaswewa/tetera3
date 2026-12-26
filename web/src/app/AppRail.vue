<script setup lang="ts">
// The rail (P1.11, plan Q12): OpenFlexure's tabs, as microscope had them, in OScope's look, as
// Tetera drew it. A link for each tab, its icon over its label: the working tabs at the top, the
// instrument's own at the bottom, and the tab shown filled with the accent. Shift+↓ and Shift+↑
// go to the next tab and the one before, round from the last to the first. At the foot, the
// sign-in's (P2.22), which shows only while the browser is signed in to a microscope that asks for
// its token, as a button that signs out, and draws nothing on loopback; the theme's switch; then
// the status indicator's place, which P1.21 fills. In a short window the tabs scroll, and the foot
// stays.
import { computed, type Component } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import { SignIn } from '../features/sign-in'
import { useShortcut } from './shortcuts'
import TabIcon from './TabIcon.vue'
import { TABS, type TabId } from './tabs'
import ThemeSwitch from './ThemeSwitch.vue'

const props = defineProps<{
  /** The tab shown, if the route is one's. */
  current: TabId | undefined
  /** The status indicator, drawn in its place: P1.21's. */
  status?: Component
}>()

const router = useRouter()

/** To the tab `step` along from the one shown, round the ends; from none, to an end. */
function go(step: 1 | -1) {
  const at = TABS.findIndex((tab) => tab.id === props.current)
  const to = at === -1 ? (step > 0 ? 0 : TABS.length - 1) : (at + step + TABS.length) % TABS.length
  const next = TABS[to]
  if (next !== undefined) void router.push({ name: next.id })
}

useShortcut(
  { keys: 'Shift+ArrowDown', description: 'The next tab', group: 'Tabs', run: () => go(1) },
  { keys: 'Shift+ArrowUp', description: 'The tab before', group: 'Tabs', run: () => go(-1) },
)

const groups = computed(() =>
  (['top', 'bottom'] as const).map((group) => ({
    group,
    tabs: TABS.filter((tab) => tab.group === group).map((tab) => ({
      ...tab,
      current: tab.id === props.current,
    })),
  })),
)
</script>

<template>
  <nav class="rail" aria-label="Tabs" :style="{ '--tabs': TABS.length }">
    <div class="tabs">
      <ul v-for="{ group, tabs } in groups" :key="group" class="group" :class="group">
        <li v-for="tab in tabs" :key="tab.id">
          <RouterLink v-slot="{ href, navigate }" :to="{ name: tab.id }" custom>
            <a
              class="tab"
              :href="href"
              :data-tab="tab.id"
              :aria-current="tab.current ? 'page' : undefined"
              @click="navigate"
            >
              <TabIcon :drawing="tab.icon" />
              <span class="label">{{ tab.label }}</span>
            </a>
          </RouterLink>
        </li>
      </ul>
    </div>
    <div class="foot">
      <SignIn />
      <ThemeSwitch />
      <div class="status" data-place="status">
        <component :is="status" v-if="status !== undefined" />
      </div>
    </div>
  </nav>
</template>

<style scoped>
/*
 * A tab is 4rem tall, as OpenFlexure's are about, and shorter in a shorter window, down to 3rem,
 * so that every tab is seen without scrolling down to a window about 41rem tall: what isn't a
 * tab takes 11rem of the window's height, the padding, the gaps and the foot; and a control's
 * more while the foot holds the sign-out's button.
 */
.rail {
  --foot: 11rem;
  --tab: clamp(3rem, (100vh - var(--foot)) / var(--tabs), 4rem);

  display: flex;
  flex-direction: column;
  min-block-size: 0;
  background: var(--surface-rail);
}

/* The tabs, scrolling in a short window, the bottom group pushed down while there is room. */
.tabs {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-block-size: 0;
  overflow-y: auto;
  padding-block: var(--space-2);
}

.group {
  display: grid;
  gap: var(--space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.bottom {
  margin-block-start: auto;
  padding-block-start: var(--space-4);
}

.tab {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: calc(var(--space-1) / 2);
  block-size: var(--tab);
  margin-inline: var(--space-1);
  border-radius: var(--radius-raised);
  color: var(--text-muted);
  font-size: var(--font-size-small);
  line-height: 1.25;
  text-align: center;
  text-decoration: none;
  transition: background-color var(--motion-short) var(--motion-curve);
}

.tab:hover {
  background: var(--surface-hover);
  color: var(--text);
}

.tab[aria-current='page'] {
  background: var(--accent-fill);
  color: var(--accent-on-fill);
}

.tab[aria-current='page']:hover {
  background: var(--accent-fill-hover);
}

.label {
  max-inline-size: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.foot {
  display: grid;
  flex: none;
  justify-items: center;
  padding-block-start: var(--space-2);
}

.rail:has([data-sign-out]) {
  --foot: calc(11rem + var(--control));
}

/* As wide as the rail and as tall as a tab: what P1.21 draws here fits it. */
.status {
  display: grid;
  place-items: center;
  inline-size: 100%;
  block-size: 4rem;
}
</style>
