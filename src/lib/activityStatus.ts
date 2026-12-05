/** Map activity service status to user-facing message. */
export type ActivityServiceStatus = "online" | "offline" | "port_in_use";

export interface ActivityStatusMessage {
  label: string;
  hint?: string;
}

/**
 * Convert activity service status to display message.
 * Pure function for testing.
 */
export function statusToMessage(status: ActivityServiceStatus): ActivityStatusMessage {
  switch (status) {
    case "online":
      return { label: "ativo" };
    case "offline":
      return {
        label: "offline",
        hint: "Rastreador de atividade não está rodando.",
      };
    case "port_in_use":
      return {
        label: "erro: porta ocupada",
        hint: "Porta 8765 já está em uso por outro programa. Verifique %LOCALAPPDATA%\\focusbrew\\tracker.log para mais detalhes.",
      };
  }
}
