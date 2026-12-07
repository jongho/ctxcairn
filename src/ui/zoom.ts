/// Zoom steps in percent for pictures and documents: close together around 100%, where a step is easiest to judge,
/// and wider apart toward the ends.
export const ZOOM_STEPS = [10, 25, 33, 50, 67, 75, 100, 125, 150, 200, 300, 400, 500, 600, 800];

/// The next step up or down from `now` (in percent), or undefined at the end of the range.
export function nextZoomStep(now: number, dir: 1 | -1): number | undefined {
  return dir > 0 ? ZOOM_STEPS.find((s) => s > now) : [...ZOOM_STEPS].reverse().find((s) => s < now);
}
