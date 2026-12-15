import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  build: {
    license: { fileName: "licenses.md" },
    rollupOptions: {
      output: { manualChunks: { react: ["react", "react-dom/client"], markdown: ["react-markdown", "remark-gfm"] } },
    },
  },
  server: { host: "127.0.0.1", port: 1420, strictPort: true, watch: { ignored: ["**/target/**", "**/src-tauri/**", "**/test-results/**"] } },
});

