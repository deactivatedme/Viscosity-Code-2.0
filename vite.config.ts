import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: [
      // y-monaco imports Monaco by a path the package's export map no longer has;
      // point it at the app's own Monaco instance.
      {
        find: /^monaco-editor\/esm\/vs\/editor\/editor\.api(\.js)?$/,
        replacement: "monaco-editor",
      },
    ],
  },
  worker: { format: "es" },
  build: {
    rollupOptions: {
      input: { main: "index.html", themePreview: "theme-preview.html" },
    },
  },
});
