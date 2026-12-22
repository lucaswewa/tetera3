/// <reference types="vitest/config" />
// The app's build, its dev server on 5080 (plan §4.6), and its unit tests (ADR-0007).
import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [vue()],
  server: {
    // The end-to-end tests give a port the system picked; by hand, 5080.
    port: Number(process.env.TETERA_WEB_PORT ?? 5080),
    strictPort: true,
  },
  build: {
    target: 'es2023',
    // The browsers with light-dark(), so the tokens ship as written and their reader reads what
    // ships: for older ones, lightningcss would rewrite them.
    cssTarget: ['chrome123', 'edge123', 'firefox120', 'safari17.5'],
  },
  test: {
    environment: 'happy-dom',
    include: ['src/**/*.test.ts'],
    // The tokens' tests read the stylesheets as text: Vitest empties CSS it isn't told to keep.
    css: { include: [/\.css(\?|$)/] },
  },
})
