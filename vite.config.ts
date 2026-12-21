import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { visualizer } from 'rollup-plugin-visualizer';
import path from 'path';

const ANALYZE = process.env.ANALYZE === '1';
// `tauri ios dev` and `tauri android dev` set this to the Mac's LAN address so
// the simulator or device can reach the dev server; desktop leaves it unset.
const TAURI_DEV_HOST = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [
    react(),
    ANALYZE &&
      visualizer({
        filename: 'dist/bundle-stats.html',
        template: 'treemap',
        gzipSize: true,
        brotliSize: true,
        open: false,
      }),
  ].filter(Boolean),
  clearScreen: false,
  server: {
    host: TAURI_DEV_HOST || false,
    port: 5173,
    strictPort: true,
    hmr: TAURI_DEV_HOST ? { protocol: 'ws', host: TAURI_DEV_HOST, port: 5174 } : undefined,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
    },
  },
  build: {
    target: ['es2022', 'chrome110', 'safari15'],
    minify: !process.env.TAURI_DEBUG,
    sourcemap: !!process.env.TAURI_DEBUG,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              debugName: 'vendor-chunks',
              name(id) {
                // Keep the bundled CHANGELOG.md (?raw) out of the main app chunk —
                // it's release-notes content, not app code, and grows every release.
                if (id.includes('CHANGELOG.md')) return 'changelog';
                if (!id.includes('node_modules')) return null;
                if (id.includes('@tiptap') || id.includes('prosemirror')) return 'tiptap-vendor';
                if (
                  id.includes('markdown-it') ||
                  id.includes('turndown') ||
                  id.includes('dompurify')
                )
                  return 'markdown-vendor';
                if (id.includes('date-fns')) return 'date-vendor';
                if (
                  id.includes('react-dom') ||
                  id.includes('/react/') ||
                  id.includes('@tauri-apps') ||
                  id.includes('lucide-react') ||
                  id.includes('/zustand/')
                )
                  return 'react-vendor';
                return null;
              },
            },
          ],
        },
      },
    },
  },
});
