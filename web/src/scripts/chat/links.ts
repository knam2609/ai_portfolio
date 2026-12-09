/**
 * Source links under an answer (AGENTS.md rule 5): only this site's own pages, and only
 * projects that exist. The API already allowlists them; this is the second check, so a
 * compromised or buggy API still can't make the widget link anywhere else.
 *
 * The link text is the site's own title for the page, never text from the stream.
 */

export interface KnownPages {
  /** Project slug -> page title, from the site build. */
  projects: Map<string, string>;
}

export interface SourceLink {
  href: string;
  title: string;
}

const PROJECT_PATH = /^\/projects\/([a-z0-9-]+)\/?$/;

export function sourceLink(url: unknown, known: KnownPages): SourceLink | null {
  if (typeof url !== 'string') return null;
  if (url === '/about' || url === '/about/') return { href: '/about/', title: 'About Nam' };
  const slug = PROJECT_PATH.exec(url)?.[1];
  if (slug === undefined) return null;
  const title = known.projects.get(slug);
  return title === undefined ? null : { href: `/projects/${slug}/`, title };
}

/** The `sources` event's links, checked and de-duplicated, in the API's order. */
export function sourceLinks(payload: unknown, known: KnownPages, max = 4): SourceLink[] {
  const sources =
    payload && typeof payload === 'object' ? (payload as { sources?: unknown }).sources : null;
  if (!Array.isArray(sources)) return [];
  const out: SourceLink[] = [];
  for (const source of sources) {
    const url = source && typeof source === 'object' ? (source as { url?: unknown }).url : null;
    const link = sourceLink(url, known);
    if (link && !out.some((l) => l.href === link.href)) out.push(link);
    if (out.length === max) break;
  }
  return out;
}

/** Parse the widget's `data-projects` attribute: `[{"slug": "...", "title": "..."}]`. */
export function parseKnownPages(json: string | undefined): KnownPages {
  const projects = new Map<string, string>();
  try {
    const list: unknown = JSON.parse(json ?? '[]');
    if (Array.isArray(list)) {
      for (const item of list) {
        const { slug, title } = (item ?? {}) as { slug?: unknown; title?: unknown };
        if (typeof slug === 'string' && /^[a-z0-9-]+$/.test(slug) && typeof title === 'string') {
          projects.set(slug, title);
        }
      }
    }
  } catch {
    // No known projects: every project link is dropped. That fails closed.
  }
  return { projects };
}
