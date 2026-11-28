import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  worker: { format: "es" },
  build: {
    rollupOptions: {
      input: { main: "index.html", themePreview: "theme-preview.html" },
    },
  },
});
