# knowledge/

The **only** source of facts about me, used in two places:
- the site's project pages (an Astro content collection reads `projects/*.md`);
- the chatbot's retrieval index (`tools/build_index.py` → `knowledge/dist/index.json`, gitignored).

## Rules

- **Everything here is public.** Assume the bot will quote any line to anyone. If you wouldn't put it on LinkedIn, it doesn't go here.
- Write in the **third person** ("Nam built…"; he/him). The bot answers *about* me, not *as* me.
- Plain facts beat marketing: numbers, decisions, trade-offs, links.
- Leave out contact details. The site links to GitHub and LinkedIn instead.
- Everything here, this README and the snapshots included, is checked by `tools/kb_lint.py` before it is indexed or merged.
- **Private projects** (Briefly, DineText, the thesis) are described and shown through snapshots, diagrams and live links, never their code. Their repos stay private.

## Files

| File | Contents |
|---|---|
| `profile.md` | 3–5 sentence summary (always included in the bot's context) |
| `skills.md` | Languages, frameworks, ML, infra, with where each was used |
| `education.md` | Degrees, thesis topic |
| `experience.md` | Roles, dates, what you did |
| `faq.md` | Common employer questions, also shown on the site when the bot is offline |
| `projects/<slug>.md` | One per project, with frontmatter (see below) |
| `snapshots/<slug>/*` | Images for a project page: png, jpg, webp or svg, at most 1 MiB each |

## Project frontmatter

The file name is the slug (`[a-z0-9-]+`). It becomes the page URL `/projects/<slug>/`, and it is the only kind of link the chatbot may emit.

```yaml
title: GridCast-AU                 # required
summary: One or two sentences.     # required; opens the write-up, and used in the bot's index
tagline: One short line.           # required, at most 90 characters; the card and page intro
highlights:                        # required, exactly 3; shown large on the project page
  - value: "37%"                   #   quoted, at most 12 characters; the first is also on the home card
    label: What the number means.  #   at most 80 characters; the write-up must say it too
stack: [Python, PostgreSQL]        # required, non-empty list
links:                             # required map; may be {} (e.g. private repo)
  repo: https://github.com/...     #   allowed keys: repo, demo, page, play
  demo: https://dinetext.com       #   values: https:// URLs or site paths starting with /
featured: true                     # required boolean
status: Complete (October 2026).   # required; say "as of <month year>" if it will change
snapshots:                         # optional; files live in snapshots/<slug>/
  - file: dashboard.png            #   plain lowercase file name
    alt: What the image shows.     #   required, at most 250 characters
```

## Adding a snapshot

1. **Look at every pixel before adding it.** No real names, phone numbers, emails, customer data, notifications, browser tabs or account names. Use demo data.
2. Copy it into `snapshots/<slug>/` and run `uv run python tools/clean_image.py --max-width 1600 <file>` to strip metadata (EXIF can hold GPS position and device details) and shrink it.
3. Add it to the project's `snapshots` list with alt text, then run `kb_lint`.

## Checks (`uv run python tools/kb_lint.py`)

- **PII patterns:** email addresses, phone numbers and other long digit runs (9–15 digits), street addresses, IP addresses.
- **Private denylist:** every term in `private_terms.txt` (gitignored, one per line, `#` comments), case-insensitive. Hits are reported by file, line and term number, never by the text itself, because CI logs may be public. CI reads the list from the `KB_PRIVATE_TERMS` secret. GitHub gives Dependabot's pull requests no secrets, so on those CI first checks that `knowledge/` is exactly what main has (main has passed the full check), then runs every check but this one.
- **Hidden text:** zero-width, bidirectional-override and other invisible control characters, which can smuggle instructions to the model.
- **Raw HTML:** none outside code spans, so nothing here can inject markup into the site.
- **Frontmatter:** the schema above, on every project file. Every listed snapshot must exist.
- **Snapshots:** allowed types only, at most 1 MiB, no metadata (EXIF, XMP, IPTC, PNG text chunks), and SVG with no script, event handlers, foreignObject, DOCTYPE or external links. SVG text also gets the PII, denylist and hidden-text checks. Pixels can't be checked automatically: step 1 above is the control.
