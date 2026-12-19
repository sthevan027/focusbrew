import type { ReactNode } from "react";

/**
 * The sidebar icons of the settings window, one family: a 24 grid, 2 px
 * rounded strokes, only `currentColor` (the button sets the color). Concepts:
 * Foco = stopwatch, Notas = a sheet with lines, Notch = a screen with the widget
 * hanging from its top edge, Geral = sliders, GitHub = a branch,
 * IA = a sparkle.
 */
function Icon({ children }: { children: ReactNode }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

export const SECTION_ICONS = {
  ai: () => (
    <Icon>
      <path d="M11 4l1.8 5.2L18 11l-5.2 1.8L11 18l-1.8-5.2L4 11l5.2-1.8z" />
      <path d="M19 16v5M16.5 18.5h5" />
    </Icon>
  ),
  activity: () => (
    <Icon>
      <polyline points="3 17 9 11 13 15 21 6" />
    </Icon>
  ),
  capture: () => (
    <Icon>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5.5 11a6.5 6.5 0 0 0 13 0" />
      <path d="M12 17.5V21" />
    </Icon>
  ),
  focus: () => (
    <Icon>
      <circle cx="12" cy="13.5" r="7.5" />
      <path d="M12 13.5V9.5" />
      <path d="M12 6V3.5" />
      <path d="M9.5 3h5" />
    </Icon>
  ),
  notes: () => (
    <Icon>
      <path d="M7 3h8l4 4v13a1 1 0 0 1-1 1H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z" />
      <path d="M15 3v4h4" />
      <path d="M9 12h6" />
      <path d="M9 16h4" />
    </Icon>
  ),
  notch: () => (
    <Icon>
      <rect x="3" y="4" width="18" height="16" rx="3" />
      <path d="M7.5 4v4a2 2 0 0 0 2 2h5a2 2 0 0 0 2-2V4z" fill="currentColor" />
    </Icon>
  ),
  general: () => (
    <Icon>
      <path d="M4 6h9" />
      <circle cx="15" cy="6" r="2.4" />
      <path d="M17.4 6H20" />
      <path d="M4 12h2.6" />
      <circle cx="9" cy="12" r="2.4" />
      <path d="M11.4 12H20" />
      <path d="M4 18h6.6" />
      <circle cx="13" cy="18" r="2.4" />
      <path d="M15.4 18H20" />
    </Icon>
  ),
  github: () => (
    <Icon>
      <circle cx="6" cy="5" r="2" />
      <circle cx="6" cy="19" r="2" />
      <circle cx="18" cy="7" r="2" />
      <path d="M6 7v10" />
      <path d="M18 9v1a5 5 0 0 1-5 5H6" />
    </Icon>
  ),
  google: () => (
    <Icon>
      <rect x="3.5" y="5" width="17" height="15.5" rx="2.5" />
      <path d="M3.5 10h17" />
      <path d="M8 3v4M16 3v4" />
    </Icon>
  ),
};
