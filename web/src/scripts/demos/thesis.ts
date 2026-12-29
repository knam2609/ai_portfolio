/**
 * `<thesis-demo>`: guess how two claims relate (docs/PLAN.md, "Demos").
 *
 * The papers and claims are invented for this page. Each pair fits exactly one of the six
 * labels on the project's page, and shows a way a quick summary would get it wrong.
 * Nothing is fetched, sent or stored.
 */
import { part } from './svg.ts';

export type Label = 'corroboration' | 'complementary' | 'scope' | 'conflict' | 'insufficient' | 'unassessable';

export interface Pair {
  question: string;
  a: string;
  b: string;
  label: Label;
  why: string;
}

export const PAIRS: readonly Pair[] = [
  {
    question: 'Does the soft gripper drop fewer boxes than the rigid one?',
    a: 'The soft gripper dropped fewer boxes than the rigid one.',
    b: 'The soft gripper dropped more boxes than a suction gripper.',
    label: 'scope',
    why: "Paper B compared it with another gripper, so it can't answer this question.",
  },
  {
    question: 'Do text reminders cut missed clinic visits?',
    a: 'Reminders cut missed visits by 8 in 100 (±3).',
    b: 'In new patients, reminders cut missed visits by 5 in 100 (±2).',
    label: 'corroboration',
    why: "Separate patients, same direction. The sizes needn't match.",
  },
  {
    question: 'Does the new map speed up delivery robots, and where?',
    a: 'In a quiet warehouse, it saved 4 minutes a trip (±1).',
    b: 'In a crowded hospital, it added 2 minutes a trip (±1).',
    label: 'complementary',
    why: 'Same comparison, different places: both results can hold.',
  },
  {
    question: 'Does the new alert spot sepsis sooner than the old one?',
    a: 'The new alert was 2 hours faster than the old one.',
    b: 'The new alert was 3 hours faster.',
    label: 'insufficient',
    why: 'Paper B never says what it was faster than.',
  },
  {
    question: 'With the same model and reviews, do examples in the prompt help?',
    a: 'Examples raised accuracy by 4 points (±1).',
    b: 'Examples lowered accuracy by 3 points (±1).',
    label: 'conflict',
    why: 'Same test, clear results, opposite directions.',
  },
  {
    question: 'Does the checklist help nurses catch drug errors?',
    a: 'With the checklist, nurses caught 6 more errors in 100 (±2).',
    b: 'The checklist helped, as Table 4 shows. (Your copy has no Table 4.)',
    label: 'unassessable',
    why: 'The result Paper B points to is missing, so there is nothing to compare.',
  },
];

class ThesisDemo extends HTMLElement {
  private index = 0;
  private score = 0;

  connectedCallback(): void {
    for (const button of this.labels()) button.addEventListener('click', () => this.answer(button));
    part(this, 'next').addEventListener('click', () => {
      this.show(this.index + 1);
      // The button that had the focus is gone: go on from the new question's first label.
      this.labels()[0]?.focus();
    });
    this.show(0);
  }

  private labels(): HTMLButtonElement[] {
    return [...this.querySelectorAll<HTMLButtonElement>('.th-label')];
  }

  private show(index: number): void {
    this.index = index % PAIRS.length;
    if (this.index === 0) this.score = 0;
    const pair = PAIRS[this.index] as Pair;
    part(this, 'count').textContent = `${this.index + 1} of ${PAIRS.length}`;
    for (const name of ['question', 'a', 'b'] as const) part(this, name).textContent = pair[name];
    part(this, 'result').textContent = '';
    part(this, 'next').hidden = true;
    for (const button of this.labels()) {
      button.disabled = false;
      button.classList.remove('is-right', 'is-wrong');
    }
  }

  private answer(chosen: HTMLButtonElement): void {
    const { label, why } = PAIRS[this.index] as Pair;
    const right = chosen.value === label;
    const last = this.index === PAIRS.length - 1;
    if (right) this.score += 1;
    for (const button of this.labels()) {
      button.disabled = true;
      if (button.value === label) button.classList.add('is-right');
      else if (button === chosen) button.classList.add('is-wrong');
    }
    const answer = this.querySelector(`.th-label[value="${label}"] strong`)?.textContent?.toLowerCase();
    part(this, 'result').textContent =
      `${right ? 'Yes' : 'Not quite'}: ${answer}. ${why}` + (last ? ` You got ${this.score} of ${PAIRS.length}.` : '');
    const next = part(this, 'next');
    next.textContent = last ? 'Start again' : 'Next';
    next.hidden = false;
    next.focus({ preventScroll: true });
  }
}

if (!customElements.get('thesis-demo')) customElements.define('thesis-demo', ThesisDemo);
