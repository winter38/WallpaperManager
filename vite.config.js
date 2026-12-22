import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// The settings window frontend lives in ui/, the build goes to dist/ (frontendDist in tauri.conf.json)
export default defineConfig({
    root: 'ui',
    plugins: [svelte()],
    clearScreen: false,
    server: { port: 5292, strictPort: true },
    build: { outDir: '../dist', emptyOutDir: true, target: 'es2022' },
});
