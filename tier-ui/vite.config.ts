import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  define: {
    'process.env': {},
  },
  server: {
    port: 1420,
    strictPort: true,
  },
  optimizeDeps: {
    include: ['@tierbolt/tier-ai'],
  },
});
