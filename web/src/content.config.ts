/**
 * The site's content comes from ../knowledge, the same files the chatbot's index is built
 * from (docs/PLAN.md, "Repo layout"), so pages and answers can't drift apart.
 *
 * kb_lint is the gate for what goes into knowledge/ (public-only, no raw HTML). The
 * schemas here repeat its frontmatter rules so a bad file also fails the site build.
 */
import { readFile } from 'node:fs/promises';

import { defineCollection } from 'astro:content';
import { glob, type Loader } from 'astro/loaders';
import { z } from 'astro/zod';

import { linkProjects, parseAbout } from './lib/about.ts';
import { parseFaq } from './lib/faq.ts';

/** A link value in project frontmatter: an https URL or a site path. */
const link = z
  .string()
  .refine((v) => v.startsWith('https://') || (v.startsWith('/') && !v.startsWith('//')), {
    error: 'links must be https:// URLs or site paths starting with /',
  });

const projects = defineCollection({
  loader: glob({ pattern: '*.md', base: '../knowledge/projects' }),
  schema: z
    .object({
      title: z.string().min(1),
      /** The short copy a visitor sees first; kb_lint has the same limits. */
      tagline: z.string().min(1).max(90),
      highlights: z
        .array(z.object({ value: z.string().min(1).max(12), label: z.string().min(1).max(80) }).strict())
        .length(3),
      summary: z.string().min(1),
      stack: z
        .array(
          z.string().min(1).refine((s) => s.split('(').length === s.split(')').length, {
            error: 'stack item with unbalanced parentheses: quote items that contain commas',
          }),
        )
        .min(1),
      links: z
        .object({
          repo: link.optional(),
          demo: link.optional(),
          page: link.optional(),
          play: link.optional(),
        })
        .strict(),
      featured: z.boolean(),
      status: z.string().min(1),
      snapshots: z
        .array(
          z
            .object({
              file: z.string().regex(/^[a-z0-9][a-z0-9._-]*\.(png|jpg|jpeg|webp|svg)$/),
              alt: z.string().min(1).max(250),
            })
            .strict(),
        )
        .default([]),
    })
    .strict(),
});

/**
 * The single-page documents (profile, experience, education, skills), split into the
 * entries the About page folds away (lib/about.ts).
 */
const ABOUT_PAGES = ['profile', 'experience', 'education', 'skills'] as const;

function aboutLoader(): Loader {
  return {
    name: 'portfolio:about',
    load: async ({ config, store, parseData, renderMarkdown, generateDigest, watcher }) => {
      const knowledge = new URL('../knowledge/', config.root);
      store.clear();
      let order = 0;
      for (const page of ABOUT_PAGES) {
        const { title, entries } = parseAbout(page, await readFile(new URL(`${page}.md`, knowledge), 'utf8'));
        for (const { body: markdown, ...entry } of entries) {
          const id = `${page}-${order}`;
          const body = linkProjects(markdown);
          const data = await parseData({ id, data: { page, title, order, ...entry } });
          store.set({ id, data, body, digest: generateDigest({ data, body }), rendered: await renderMarkdown(body) });
          order += 1;
        }
      }
      watcher?.add(ABOUT_PAGES.map((page) => new URL(`${page}.md`, knowledge).pathname));
    },
  };
}

const about = defineCollection({
  loader: aboutLoader(),
  schema: z
    .object({
      page: z.enum(ABOUT_PAGES),
      title: z.string().min(1),
      order: z.number().int(),
      kind: z.enum(['intro', 'section', 'skill']),
      heading: z.string().min(1),
      note: z.string().min(1).optional(),
      group: z.string().min(1).optional(),
      short: z.boolean(),
    })
    .strict(),
});

/**
 * One file outside src/, read at build time as a single entry. `parse` turns its text
 * into the entry's data.
 */
function singleFile(id: string, path: string, parse: (text: string) => Record<string, unknown>): Loader {
  return {
    name: `portfolio:${id}`,
    load: async ({ config, store, parseData, generateDigest, watcher }) => {
      const url = new URL(path, config.root);
      const text = await readFile(url, 'utf8');
      store.clear();
      store.set({ id, data: await parseData({ id, data: parse(text) }), digest: generateDigest(text) });
      watcher?.add(url.pathname);
    },
  };
}

/** knowledge/faq.md as plain-text questions and answers (see lib/faq.ts). */
const faq = defineCollection({
  loader: singleFile('faq', '../knowledge/faq.md', (text) => ({ ...parseFaq(text) })),
  schema: z
    .object({
      title: z.string().min(1),
      items: z.array(z.object({ question: z.string().min(1), answer: z.array(z.string().min(1)).min(1) })).min(1),
    })
    .strict(),
});

/** The chatbot's system prompt, published on the privacy page (AGENTS.md rule 3). */
const prompts = defineCollection({
  loader: singleFile('system', '../api/prompts/system.txt', (text) => ({ text })),
  schema: z.object({ text: z.string().min(1) }).strict(),
});

export const collections = { projects, about, faq, prompts };
