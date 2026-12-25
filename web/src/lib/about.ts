/**
 * Splits a single-page knowledge document (profile, experience, education, skills) into
 * the pieces the About page folds away: one entry per "## Heading", and one per
 * "- **Skill:** ..." bullet in a section made only of those.
 *
 * Nothing is dropped. A section that mixes skill bullets with other text fails the build,
 * because half of it would otherwise disappear from the page.
 */

export interface AboutEntry {
  /** `intro`: text before the first heading. `skill`: one bullet of a skills group. */
  kind: 'intro' | 'section' | 'skill';
  heading: string;
  /** Dates, shown next to the heading. */
  note?: string;
  /** The "## Heading" a skill belongs to. */
  group?: string;
  /** Short enough to show without folding. */
  short: boolean;
  /** Markdown. */
  body: string;
}

export interface AboutPage {
  title: string;
  entries: AboutEntry[];
}

export class AboutError extends Error {}

const SKILL = /^- \*\*(.+?):\*\* (.+)$/;
/** "Data Analyst Intern, Some Lab (November 2024 to January 2025)": a year marks dates. */
const TRAILING_DATES = /^(.+?) \(([^()]*\b20\d\d\b[^()]*)\)$/;
const WHEN = /^- \*\*When:\*\* ([^.]+)\./m;
const SHORT_CHARS = 80;

/** Names the documents use for projects -> the page to link. */
const PROJECT_NAMES: Record<string, string> = {
  'GridCast-AU': 'gridcast',
  edge_royale: 'edge-royale',
  MiniMe: 'minime',
  Briefly: 'briefly',
  DineText: 'dinetext',
  'VN-Index': 'vn-index',
  thesis: 'thesis-eval',
};
const PROJECT_NAME = new RegExp(`\\b(?:${Object.keys(PROJECT_NAMES).join('|')})\\b`, 'g');

/** Link the first mention of each project to its page. */
export function linkProjects(markdown: string): string {
  const seen = new Set<string>();
  return markdown.replace(PROJECT_NAME, (name) => {
    if (seen.has(name)) return name;
    seen.add(name);
    return `[${name}](/projects/${PROJECT_NAMES[name]}/)`;
  });
}

export function parseAbout(id: string, markdown: string): AboutPage {
  const text = markdown.replace(/\r\n?/g, '\n');
  const title = /^# (.+)\n/.exec(text);
  if (!title?.[1]) throw new AboutError(`knowledge/${id}.md must start with a "# Title" line`);

  const [intro = '', ...sections] = text.slice(title[0].length).split(/^## /m);
  const entries: AboutEntry[] = [];
  if (intro.trim()) {
    entries.push({ kind: 'intro', heading: title[1].trim(), short: false, body: intro.trim() });
  }

  for (const section of sections) {
    const end = section.indexOf('\n');
    const heading = (end === -1 ? section : section.slice(0, end)).trim();
    // The page's own headings go down to <h3>, so deeper ones move down a level too.
    const body = (end === -1 ? '' : section.slice(end)).trim().replace(/^(#{3,5}) /gm, '$1# ');
    if (!heading || !body) throw new AboutError(`knowledge/${id}.md: "## ${heading}" is empty`);

    const lines = body.split('\n').filter((line) => line.trim());
    if (id === 'skills' && lines.some((line) => SKILL.test(line))) {
      for (const line of lines) {
        const skill = SKILL.exec(line);
        if (!skill?.[1] || !skill[2]) {
          throw new AboutError(
            `knowledge/${id}.md: "## ${heading}" must be only "- **Skill:** text" lines`,
          );
        }
        entries.push({ kind: 'skill', heading: skill[1], group: heading, short: false, body: skill[2] });
      }
      continue;
    }

    const dated = TRAILING_DATES.exec(heading);
    const note = dated?.[2] ?? WHEN.exec(body)?.[1];
    entries.push({
      kind: 'section',
      heading: dated?.[1] ?? heading,
      ...(note ? { note } : {}),
      short: lines.length === 1 && body.length <= SHORT_CHARS,
      body,
    });
  }
  return { title: title[1].trim(), entries };
}
