/**
 * knowledge/faq.md as question/answer pairs. The About page shows them, and the chat
 * widget shows them when the assistant is offline (docs/PLAN.md, "Offline fallback").
 *
 * The FAQ is plain text on purpose: one "# Title", then "## Question" headings, each
 * followed by paragraphs. Anything that needs Markdown rendering (links, emphasis, code,
 * lists, tables, HTML) fails the build with a clear message instead of showing raw
 * syntax to visitors.
 */

export interface FaqItem {
  question: string;
  /** Paragraphs of plain text. */
  answer: string[];
}

export interface Faq {
  title: string;
  items: FaqItem[];
}

export class FaqError extends Error {}

/** Markdown syntax this parser does not render. Underscores are allowed (edge_royale). */
const MARKUP = /[[\]`*<>|]|^\s*(?:[-+]\s|\d+\.\s|>)/;

export function parseFaq(markdown: string): Faq {
  const lines = markdown.replace(/\r\n?/g, '\n').split('\n');
  let title = '';
  const items: FaqItem[] = [];
  let paragraph: string[] = [];

  const endParagraph = () => {
    if (paragraph.length === 0) return;
    const current = items.at(-1);
    if (!current) {
      throw new FaqError('faq.md: text before the first "## Question" heading');
    }
    current.answer.push(paragraph.join(' '));
    paragraph = [];
  };

  lines.forEach((line, index) => {
    const where = `faq.md line ${index + 1}`;
    if (line.startsWith('# ')) {
      if (title || items.length > 0) throw new FaqError(`${where}: only one "# Title" allowed`);
      title = line.slice(2).trim();
    } else if (line.startsWith('## ')) {
      endParagraph();
      items.push({ question: line.slice(3).trim(), answer: [] });
    } else if (line.startsWith('#')) {
      throw new FaqError(`${where}: use "## " for questions; deeper headings aren't shown`);
    } else if (line.trim() === '') {
      endParagraph();
    } else {
      if (MARKUP.test(line)) {
        throw new FaqError(
          `${where}: the FAQ must be plain text (no links, emphasis, code, lists or HTML)`,
        );
      }
      paragraph.push(line.trim());
    }
  });
  endParagraph();

  if (!title) throw new FaqError('faq.md: missing "# Title" line');
  if (items.length === 0) throw new FaqError('faq.md: no "## Question" headings');
  for (const item of items) {
    if (item.answer.length === 0) {
      throw new FaqError(`faq.md: "${item.question}" has no answer`);
    }
  }
  return { title, items };
}
