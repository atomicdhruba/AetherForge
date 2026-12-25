import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**", "**/crates/**", "**/target/**"],
    },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (id.includes("node_modules")) {
            if (
              id.includes("/react/") ||
              id.includes("/react-dom/") ||
              id.includes("/scheduler/")
            ) {
              return "react";
            }
            if (id.includes("@xterm/")) {
              return "xterm";
            }
            if (
              id.includes("@uiw/react-codemirror") ||
              id.includes("@codemirror/") ||
              id.includes("@lezer/") ||
              id.includes("codemirror")
            ) {
              return "codemirror";
            }
            if (id.includes("lucide-react")) {
              return "lucide";
            }
          }
          return undefined;
        },
      },
    },
  },
});
