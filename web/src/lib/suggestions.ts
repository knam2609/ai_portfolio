/**
 * Starter questions, on the home page and in the chat panel. Each must be a golden case
 * in tools/evals/golden.yaml (a unit test checks), so the site never suggests a question
 * the assistant hasn't been shown to answer.
 */
export const HOME_SUGGESTIONS = [
  "What's his strongest project?",
  'Does he have deep learning experience?',
  'Why should we hire him?',
] as const;

export const PANEL_SUGGESTIONS = [
  'What is GridCast-AU?',
  'What kind of roles is Nam looking for?',
  "What is Nam's thesis about?",
] as const;
