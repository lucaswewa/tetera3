// Starts the app in the page (ADR-0007), with its tokens, base styles and Pinia. The shell is
// `src/app/index.ts`'s, when P1.11 has added it: its `install` takes the app (its router and
// all), and its `root` is mounted. Until then a page says so. In development, `#/dev/gallery` is
// the component gallery, which a production build leaves out.
import { createPinia } from 'pinia'
import { createApp, h, type App, type Component } from 'vue'
import './theme/tokens.css'
import './theme/base.css'
import './ui/layer.css'

/** What the shell gives: its root component, and what it adds to the app. */
interface Shell {
  readonly root: Component
  readonly install?: (app: App) => void
}

const shells = import.meta.glob<Shell>('./app/index.ts', { eager: true })
const shell = Object.values(shells)[0]

async function start(): Promise<void> {
  let root: Component
  if (import.meta.env.DEV && location.hash.startsWith('#/dev/gallery')) {
    root = (await import('./dev/GalleryPage.vue')).default
  } else {
    root = shell?.root ?? { render: () => h('main', h('h1', 'Tetera')) }
  }
  const app = createApp(root)
  app.use(createPinia())
  if (root === shell?.root) shell.install?.(app)
  app.mount('#app')
}

void start()
