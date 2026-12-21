import { describe, expect, it } from "vitest";
import { sidecarName } from "./prepare-tracker";

describe("sidecarName", () => {
  it("leva o triple do alvo no nome, como o Tauri exige", () => {
    expect(sidecarName("x86_64-pc-windows-msvc")).toBe("focusbrew-tracker-x86_64-pc-windows-msvc.exe");
  });
});
