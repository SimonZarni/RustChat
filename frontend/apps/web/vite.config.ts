import react from '@vitejs/plugin-react'
import { readFileSync } from 'node:fs'
import { configDefaults, defineConfig } from 'vitest/config'

// Optional local HTTPS, for example with an mkcert certificate. Both paths or neither.
const { RUSTCHAT_DEV_TLS_CERT: certPath, RUSTCHAT_DEV_TLS_KEY: keyPath } = process.env
const https = certPath && keyPath ? { cert: readFileSync(certPath), key: readFileSync(keyPath) } : undefined

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  build: {
    rolldownOptions: {
      output: {
        // Keep the rarely changing framework in its own cacheable chunk, apart from application code.
        codeSplitting: { groups: [{ name: 'react', test: /node_modules[/\\](react|react-dom|scheduler)[/\\]/ }] },
      },
    },
  },
  server: {
    https,
    proxy: {
      '/api': { target: 'http://127.0.0.1:8080', changeOrigin: true, ws: true },
      // LiveKit signalling, so an HTTPS page can reach the local server over wss.
      '/rtc': { target: 'http://127.0.0.1:7880', ws: true },
    },
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test-setup.ts'],
    globals: false,
    exclude: [...configDefaults.exclude, 'e2e/**'],
  },
})
