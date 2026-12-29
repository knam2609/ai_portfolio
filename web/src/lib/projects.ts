import { getCollection, type CollectionEntry } from 'astro:content';
import type { ImageMetadata } from 'astro';

export type Project = CollectionEntry<'projects'>;

/**
 * Display order (docs/PLAN.md, "Site"): the featured projects first, then the rest.
 * A project missing from this list still appears, after these, in title order.
 */
const ORDER = ['gridcast', 'edge-royale', 'briefly', 'thesis-eval', 'minime', 'vn-index', 'dinetext'];

/** The snapshot that stands for a project on cards, when it isn't the first one. */
const COVERS: Record<string, string> = {
  // The first shows a news story, blurred because it names real people.
  briefly: 'chat.png',
};

export const SLUG = /^[a-z0-9-]+$/;

export async function getProjects(): Promise<Project[]> {
  const projects = await getCollection('projects');
  for (const p of projects) {
    if (!SLUG.test(p.id)) throw new Error(`project file name is not a valid slug: ${p.id}`);
  }
  const rank = (p: Project) => {
    const i = ORDER.indexOf(p.id);
    return i === -1 ? ORDER.length : i;
  };
  return projects.sort(
    (a, b) =>
      Number(b.data.featured) - Number(a.data.featured) ||
      rank(a) - rank(b) ||
      a.data.title.localeCompare(b.data.title),
  );
}

/** Link labels shown on project pages, in this order. */
export const LINK_LABELS = {
  demo: 'Live site',
  play: 'Play',
  page: 'Project page',
  repo: 'Source on GitHub',
} as const;

export function projectLinks(project: Project): { label: string; href: string }[] {
  const links = project.data.links;
  return (Object.keys(LINK_LABELS) as (keyof typeof LINK_LABELS)[])
    .filter((key) => links[key])
    .map((key) => ({ label: LINK_LABELS[key], href: links[key] as string }));
}

/** Every snapshot image in the knowledge base, keyed by "<slug>/<file>". */
const IMAGES = import.meta.glob<ImageMetadata>(
  '../../../knowledge/snapshots/*/*.{png,jpg,jpeg,webp,svg}',
  { eager: true, import: 'default' },
);

export interface Snapshot {
  /** Its file name in the project's snapshot folder. */
  file: string;
  image: ImageMetadata;
  alt: string;
  /** Shown on the project's card; the card's image turns into this one (global.css). */
  cover: boolean;
}

/** "Nam's thesis (Comparability-Aware ...)" -> "Nam's thesis", for cards and links. */
export function shortTitle(project: Project): string {
  return project.data.title.replace(/ \(.+\)$/, '');
}

export function projectSnapshots(project: Project): Snapshot[] {
  const cover = COVERS[project.id] ?? project.data.snapshots[0]?.file;
  return project.data.snapshots.map(({ file, alt }) => {
    const key = `../../../knowledge/snapshots/${project.id}/${file}`;
    const image = IMAGES[key];
    if (!image) throw new Error(`missing snapshot knowledge/snapshots/${project.id}/${file}`);
    return { file, image, alt, cover: file === cover };
  });
}
