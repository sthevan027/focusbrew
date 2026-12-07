import { describe, it, expect } from "vitest";
import { statusToMessage, type ActivityServiceStatus } from "./activityStatus";

describe("statusToMessage", () => {
  it("converts online to ativo", () => {
    const msg = statusToMessage("online");
    expect(msg.label).toBe("ativo");
    expect(msg.hint).toBeUndefined();
  });

  it("converts offline to offline with hint", () => {
    const msg = statusToMessage("offline");
    expect(msg.label).toBe("offline");
    expect(msg.hint).toContain("Rastreador de atividade");
    expect(msg.hint).toContain("não está rodando");
  });

  it("converts port_in_use to error message with log hint", () => {
    const msg = statusToMessage("port_in_use");
    expect(msg.label).toContain("porta ocupada");
    expect(msg.hint).toContain("8765");
    expect(msg.hint).toContain("outro programa");
    expect(msg.hint).toContain("tracker.log");
  });

  it("covers all status values", () => {
    const statuses: ActivityServiceStatus[] = ["online", "offline", "port_in_use"];
    statuses.forEach((status) => {
      const msg = statusToMessage(status);
      expect(msg.label).toBeTruthy();
      expect(typeof msg.label).toBe("string");
    });
  });
});
