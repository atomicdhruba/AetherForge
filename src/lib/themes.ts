import type { ThemePreset } from "../types/ipc";

export interface ThemeMeta {
  id: ThemePreset;
  label: string;
  tagline: string;
  isDark: boolean;
  canvas: string;
  surface: string;
  elevated: string;
  border: string;
  text: string;
  muted: string;
  accent: string;
  accentHover: string;
  accentSoft: string;
  accentFg: string;
  secondary: string;
  xtermCursor: string;
}

export const THEME_PRESETS: ThemeMeta[] = [
  {
    id: "obsidian_ember",
    label: "Dark (Obsidian Amber)",
    tagline: "Obsidian dark · amber accent",
    isDark: true,
    canvas: "#09090b",
    surface: "#111114",
    elevated: "#18181c",
    border: "#27272a",
    text: "#f4f4f5",
    muted: "#a1a1aa",
    accent: "#f59e0b",
    accentHover: "#fbbf24",
    accentSoft: "rgba(245, 158, 11, 0.16)",
    accentFg: "#09090b",
    secondary: "#10b981",
    xtermCursor: "#f59e0b",
  },
  {
    id: "polar_daylight",
    label: "Light (Polar Daylight)",
    tagline: "Clean daylight · cobalt accent",
    isDark: false,
    canvas: "#f8fafc",
    surface: "#ffffff",
    elevated: "#f1f5f9",
    border: "#e2e8f0",
    text: "#0f172a",
    muted: "#64748b",
    accent: "#2563eb",
    accentHover: "#3b82f6",
    accentSoft: "rgba(37, 99, 235, 0.12)",
    accentFg: "#ffffff",
    secondary: "#0284c7",
    xtermCursor: "#2563eb",
  },
];

export function normalizeThemePreset(raw?: string): ThemePreset {
  if (raw === "polar_daylight" || raw === "light") return "polar_daylight";
  return "obsidian_ember";
}

export function getThemeMeta(id: ThemePreset): ThemeMeta {
  return THEME_PRESETS.find((t) => t.id === id) ?? THEME_PRESETS[0];
}

export function applyThemeToDocument(id: ThemePreset): ThemeMeta {
  const meta = getThemeMeta(id);
  const html = document.documentElement;
  html.setAttribute("data-theme", meta.id);
  if (meta.isDark) {
    html.classList.add("dark");
    html.classList.remove("light");
  } else {
    html.classList.remove("dark");
    html.classList.add("light");
  }
  return meta;
}
