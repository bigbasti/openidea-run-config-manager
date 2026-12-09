/** Brand icons (`icons/<brand>[-light].svg`) and the monochrome glyphs of `icons/actions/`. */

const brands = import.meta.glob("./icons/*.svg", { eager: true, query: "?url", import: "default" }) as Record<string, string>;
const glyphs = import.meta.glob("./icons/actions/*.svg", { eager: true, query: "?raw", import: "default" }) as Record<string, string>;

/**
 * Brand SVGs come as a gray variant for dark themes and a dark gray `-light` one for light themes.
 * `file` names the variant used.
 */
export function brandIcon(brand: string, dark: boolean): { src: string; file: string } | undefined {
  for (const file of dark ? [`${brand}.svg`] : [`${brand}-light.svg`, `${brand}.svg`]) {
    const src = brands[`./icons/${file}`];
    if (src) return { src, file };
  }
  return undefined;
}

/** A 16 px `currentColor` glyph. */
export function Glyph({ name, className }: { name: string; className?: string }) {
  return (
    <span
      className={className ? `glyph ${className}` : "glyph"}
      aria-hidden="true"
      data-glyph={name}
      dangerouslySetInnerHTML={{ __html: glyphs[`./icons/actions/${name}.svg`] ?? "" }}
    />
  );
}
