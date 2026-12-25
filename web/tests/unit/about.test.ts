import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { AboutError, linkProjects, parseAbout } from '../../src/lib/about.ts';

const real = (id: string) =>
  parseAbout(id, readFileSync(new URL(`../../../knowledge/${id}.md`, import.meta.url), 'utf8'));

describe('parseAbout', () => {
  it('splits the real documents', () => {
    expect(real('profile').entries.map((e) => e.kind)).toEqual(['intro']);

    const roles = real('experience').entries.filter((e) => e.kind === 'section');
    expect(roles.length).toBeGreaterThanOrEqual(7);
    for (const role of roles) {
      expect(role.note, role.heading).toMatch(/20\d\d/);
      expect(role.heading, 'dates belong in the note').not.toMatch(/20\d\d/);
    }

    const education = real('education').entries;
    expect(education[0]?.note).toBe('July 2025 to the present');
    expect(education.find((e) => e.heading === 'Certification')?.short).toBe(true);

    const skills = real('skills').entries;
    expect(skills.find((e) => e.heading === 'Forecasting')).toMatchObject({
      kind: 'skill',
      group: 'Machine learning and statistics',
    });
    expect(skills.find((e) => e.heading === 'Spoken languages')).toMatchObject({ kind: 'section', short: true });
  });

  it('keeps brackets that are not dates in the heading', () => {
    const page = parseAbout('education', '# T\n\n## Bachelor (Data Science)\n\nText.\n');
    expect(page.entries[0]).toMatchObject({ heading: 'Bachelor (Data Science)' });
    expect(page.entries[0]).not.toHaveProperty('note');
  });

  it('fails instead of dropping text', () => {
    expect(() => parseAbout('skills', '# S\n\n## G\n\n- **A:** one\n\nLoose text.\n')).toThrow(AboutError);
    expect(() => parseAbout('experience', '# E\n\n## Empty role\n')).toThrow(/is empty/);
    expect(() => parseAbout('profile', 'No title.\n')).toThrow(/must start with/);
  });
});

describe('linkProjects', () => {
  it('links the first mention of each project only', () => {
    expect(linkProjects('MiniMe, then edge_royale, then MiniMe.')).toBe(
      '[MiniMe](/projects/minime/), then [edge_royale](/projects/edge-royale/), then MiniMe.',
    );
  });

  it('leaves other words alone', () => {
    expect(linkProjects('hypothesis testing, **Thesis:** x')).toBe('hypothesis testing, **Thesis:** x');
  });
});
