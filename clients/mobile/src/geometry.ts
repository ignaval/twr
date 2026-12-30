export interface Posture {
  orientation: "none" | "vertical" | "horizontal";
  state?: string;
  separating?: boolean;
  left?: number;
  top?: number;
  width?: number;
  height?: number;
  occlusionTop?: number;
  safeAreaInsets?: { top: number; left: number; right: number; bottom: number };
  occlusions?: { left: number; top: number; width: number; height: number }[];
}

// When the keyboard consumes the lower pane, keep controls above the hinge.
// 160px accommodates terminal tabs, keys and a small readable terminal surface.
export function usableViewportHeight(posture: Posture, viewportHeight: number) {
  const top = posture.top || 0;
  const bottom = top + (posture.height || 0);
  return posture.orientation === "horizontal" &&
    (posture.separating || posture.state === "half-opened") &&
    top >= 180 &&
    viewportHeight - bottom < 160
    ? Math.min(viewportHeight, top)
    : viewportHeight;
}

// The body's horizontal safe area may already exclude a corner camera. Add top
// space only for occlusions that still intersect that usable horizontal span.
// Retain the native conservative inset if an older bridge lacks exact regions.
export function topOcclusionInset(
  posture: Posture,
  left: number,
  right: number,
) {
  const fallback = Math.max(0, posture.occlusionTop || 0);
  const regions = posture.occlusions;
  if (
    !regions ||
    !Number.isFinite(left) ||
    !Number.isFinite(right) ||
    right <= left
  )
    return fallback;
  if (
    regions.some(
      (region) =>
        ![region.left, region.top, region.width, region.height].every(
          Number.isFinite,
        ) ||
        region.width < 0 ||
        region.height < 0,
    )
  )
    return fallback;
  if (regions.length === 0) return 0;
  const safeTop = posture.safeAreaInsets?.top;
  if (safeTop === undefined || !Number.isFinite(safeTop) || safeTop < 0)
    return fallback;
  return Math.max(
    0,
    ...regions
      .filter(
        (region) =>
          region.top <= safeTop + 1 &&
          region.width > 0 &&
          region.height > 0 &&
          region.left < right &&
          region.left + region.width > left,
      )
      .map((region) => region.top + region.height),
  );
}

/** The app's text size these heights were chosen at (style.css's default `--text-size`). */
const BASE_TEXT = 13;

/** How short the content area is, for the conveniences that step aside in a short one
 * (mobile.css's `short-content` and `tiny-content`): 400 and 300 px at the default text
 * size, and as many lines of text at a larger one. A phone at the largest text holds as few
 * lines as a short screen does, and the crew strip and the latest-message shortcut would
 * push the message box under the terminals there just the same. */
export function contentFit(height: number, textSize: number) {
  const scale =
    Number.isFinite(textSize) && textSize > BASE_TEXT
      ? textSize / BASE_TEXT
      : 1;
  return { short: height <= 400 * scale, tiny: height <= 300 * scale };
}
