import { defineConfig } from "vitest/config";

// jsdom for the React tree; the tests never touch a real socket (§10 "wizard" gate).
export default defineConfig({
    test: {
        environment: "jsdom",
        include: ["tests/**/*.test.{ts,tsx}"],
    },
});
