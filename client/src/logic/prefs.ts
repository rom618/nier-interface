export type Glass = "off" | "light" | "medium" | "strong";
export type TextSize = "small" | "default" | "large";

export interface Prefs {
  glass: Glass;
  textSize: TextSize;
  detailOpen: boolean;
  blur: boolean;
}

export const DEFAULT_PREFS: Prefs = { glass: "off", textSize: "default", detailOpen: false, blur: true };

export const GLASS: Record<Glass, { bg: number; surface: number } | null> = {
  off: null,
  light: { bg: 85, surface: 92 },
  medium: { bg: 70, surface: 84 },
  strong: { bg: 50, surface: 72 },
};

export const TEXT_PX: Record<TextSize, number> = { small: 15, default: 16, large: 17.5 };

export function parsePrefs(raw: string | null): Prefs {
  try {
    const v = JSON.parse(raw ?? "{}") as Partial<Prefs>;
    return {
      glass: v.glass && v.glass in GLASS ? v.glass : DEFAULT_PREFS.glass,
      textSize: v.textSize && v.textSize in TEXT_PX ? v.textSize : DEFAULT_PREFS.textSize,
      detailOpen: typeof v.detailOpen === "boolean" ? v.detailOpen : DEFAULT_PREFS.detailOpen,
      blur: typeof v.blur === "boolean" ? v.blur : DEFAULT_PREFS.blur,
    };
  } catch {
    return { ...DEFAULT_PREFS };
  }
}
