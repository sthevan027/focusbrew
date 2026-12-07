/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  test: {
    // Intl.NumberFormat initialization is slow on first CI run; allow extra time
    testTimeout: 10000,
  },
});
