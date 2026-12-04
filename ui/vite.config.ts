import { defineConfig } from "vite";

// `tauri.conf.json` points `frontendDist` at `../dist`. `tsc` alone only emitted the modules, so
// the window had no `index.html` and no bundled React — it came up blank (T-143). Vite emits the
// HTML entry plus one bundle with the dependencies inlined; `tsc --build` still runs first as the
// typecheck, and `emptyOutDir` keeps its module output out of what ships.
export default defineConfig({
    build: {
        outDir: "dist",
        emptyOutDir: true,
        target: "es2021",
    },
});
