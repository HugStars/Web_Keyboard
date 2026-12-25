import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

const root = fileURLToPath(new URL('./web', import.meta.url))
const outDir = fileURLToPath(new URL('./src-tauri/src/command_ws/web-dist', import.meta.url))

export default defineConfig({
    root,
    plugins: [vue()],
    resolve: {
        alias: {
            '@': fileURLToPath(new URL('./web/src', import.meta.url))
        }
    },
    server: {
        port: 5180,
        strictPort: true,
        proxy: {
            '/ws': { target: 'http://127.0.0.1:8765', ws: true },
            '/auth': 'http://127.0.0.1:8765',
            '/cert.cer': 'http://127.0.0.1:8765',
            '/lock_screen': 'http://127.0.0.1:8765',
            '/shutdown': 'http://127.0.0.1:8765',
            '/cancel_shutdown': 'http://127.0.0.1:8765',
            '/screen_shot': 'http://127.0.0.1:8765'
        }
    },
    build: {
        outDir,
        emptyOutDir: true,
        cssCodeSplit: false,
        rollupOptions: {
            output: {
                entryFileNames: 'assets/app.js',
                chunkFileNames: 'assets/[name].js',
                assetFileNames: (assetInfo) => {
                    const name = assetInfo.name || assetInfo.names?.[0] || ''
                    if (name.endsWith('.css')) return 'assets/app.css'
                    return 'assets/[name][extname]'
                }
            }
        }
    }
})
