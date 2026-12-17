import { defineConfig } from 'vite';

// Bundles the webview page (src/app.ts and its dependencies) into ../player.js, loaded by
// ../player.html. Run `npm install && npm run build` here after changing the sources.
export default defineConfig({
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    minify: 'esbuild',
    target: 'es2022',
    lib: {
      entry: 'src/app.ts',
      formats: ['iife'],
      name: 'GpuTubeShaka',
      fileName: () => 'player.js',
    },
    rollupOptions: { output: { inlineDynamicImports: true } },
  },
});
