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
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes('node_modules/react') || id.includes('node_modules/react-dom')) {
            return 'vendor-react';
          }
          if (id.includes('node_modules/lucide-react')) {
            return 'vendor-icons';
          }
          if (id.includes('node_modules/@google/genai')) {
            return 'vendor-ai';
          }
        },
      },
    },
  },
});
