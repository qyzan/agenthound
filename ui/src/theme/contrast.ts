// WCAG 2.2 relative luminance and contrast (§1.4.3): the theme test proves the palette, so a colour
// that only looks readable on the canvas fails here instead of in the window.

/** sRGB channel (0–255) to its linear-light value, per §1.4.3's definition. */
function linear(channel: number): number {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

/** `#RRGGBB` to its relative luminance, 0 (black) to 1 (white). */
export function relativeLuminance(hex: string): number {
    const match = /^#([0-9a-f]{6})$/i.exec(hex);
    if (!match) throw new Error(`not a six-digit hex colour: ${hex}`);
    const value = parseInt(match[1], 16);
    const r = linear((value >> 16) & 0xff);
    const g = linear((value >> 8) & 0xff);
    const b = linear(value & 0xff);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Contrast ratio of two colours, 1:1 (same) to 21:1 (black on white). */
export function contrastRatio(foreground: string, background: string): number {
    const a = relativeLuminance(foreground);
    const b = relativeLuminance(background);
    return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
