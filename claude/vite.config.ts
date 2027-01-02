import { defineConfig } from "vite";

// One file with everything in it, because the Claude app installs no packages.
export default defineConfig({
  publicDir: "public",
  ssr: { noExternal: true },
  build: {
    ssr: "src/main.ts",
    target: "node20",
    minify: false,
    rollupOptions: { output: { entryFileNames: "relay.mjs" } },
  },
});
