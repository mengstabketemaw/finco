import { createReadStream, existsSync, readFileSync } from 'node:fs'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig, type Connect, type Plugin } from 'vite'

const { version } = JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8'))

/**
 * Serves dev-data.json (real transactions) to the browser preview only. It
 * must never sit in public/: that is copied into every build, and the
 * Android builds are published.
 */
function devData(): Plugin {
  const file = new URL('./dev-data.json', import.meta.url)
  const serve = ({ middlewares }: { middlewares: Connect.Server }) => {
    middlewares.use('/dev-data.json', (_req, res) => {
      res.setHeader('Content-Type', 'application/json')
      if (existsSync(file)) createReadStream(file).pipe(res)
      else res.end('[]')
    })
  }
  return { name: 'dev-data', configureServer: serve, configurePreviewServer: serve }
}

// Tauri expects a fixed dev port and handles the screen itself.
export default defineConfig({
  plugins: [svelte(), devData()],
  define: { __APP_VERSION__: JSON.stringify(version) },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
})
