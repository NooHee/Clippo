import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import path from 'path';
import { fileURLToPath } from 'url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// Builds the same React renderer for the Tauri prototype. The CSP lives in
// src-tauri/tauri.conf.json instead of a <meta> tag, so Tauri can add its IPC origins to it.
export default defineConfig({
  plugins: [react()],
  root: path.resolve(__dirname, 'src/tauri-web'),
  base: './',
  clearScreen: false,
  build: {
    outDir: path.resolve(__dirname, 'dist/renderer-tauri'),
    emptyOutDir: true,
  },
  server: {
    port: 5174,
    strictPort: true,
  },
  resolve: {
    alias: {
      '@shared': path.resolve(__dirname, 'src/shared'),
    },
  },
});
