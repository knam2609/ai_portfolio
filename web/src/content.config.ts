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
 * The single-page documents (profile, skills, education, experience), rendered as
 * sections of the About page. The loader takes each file's "# Title" as the section
 * title and moves every other heading down one level, so the page keeps one <h1>.
 */
const ABOUT_SECTIONS = ['profile', 'experience', 'education', 'skills'] as const;

function aboutLoader(): Loader {
  return {
    name: 'portfolio:about-sections',
    load: async ({ config, store, parseData, renderMarkdown, generateDigest, watcher }) => {
      const knowledge = new URL('../knowledge/', config.root);
      store.clear();
      for (const [order, id] of ABOUT_SECTIONS.entries()) {
        const url = new URL(`${id}.md`, knowledge);
        const raw = await readFile(url, 'utf8');
        const match = /^# (.+)\n/.exec(raw);
        const title = match?.[1]?.trim();
        if (!match || !title) {
          throw new Error(`knowledge/${id}.md must start with a "# Title" line`);
        }
        const body = raw
          .slice(match[0].length)
          .replace(/^(#{2,5}) /gm, (_, hashes: string) => `${hashes}# `);
        const data = await parseData({ id, data: { title, order } });
        store.set({
          id,
          data,
          body,
          digest: generateDigest(raw),
          rendered: await renderMarkdown(body),
        });
      }
      watcher?.add(ABOUT_SECTIONS.map((id) => new URL(`${id}.md`, knowledge).pathname));
    },
  };
}

const about = defineCollection({
  loader: aboutLoader(),
  schema: z.object({ title: z.string().min(1), order: z.number().int() }).strict(),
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
