---
title: Briefly
summary: A mobile news and companion app designed for older people. It offers curated Australian news summaries read aloud, a text companion with memory the user reviews and approves, and a push-to-talk voice prototype, on a low-cost AWS backend.
tagline: A news and companion app designed for older people.
highlights:
  - value: "3"
    label: "versions built: news, then a chat companion, then voice"
  - value: "0"
    label: "memories saved without the user's approval, by design"
  - value: "444"
    label: "automated tests in the last full run (377 backend, 67 mobile)"
stack: [TypeScript, React Native (Expo), Python, FastAPI, SQLAlchemy, Alembic, PostgreSQL, pgvector, OpenAI API, "AWS (Cognito, Polly, S3, CloudWatch)", Terraform]
links: {}
featured: false
status: Three versions complete. A small pilot is on hold pending accessibility retests. The source code is private; the snapshots come from the staging environment with a demo account and fictional chat content.
snapshots:
  - file: today.png
    alt: The Today tab with a prepared news summary card, its source and time, and Read aloud and Open article buttons. The story's headline and summary are blurred because they name real people.
  - file: chat.png
    alt: The Chat tab on a demo account. A user asks for a gentle activity to share with a visiting granddaughter, and the companion suggests making a photo album together.
  - file: memory.png
    alt: The Memory tab, headed "You decide what Briefly remembers", showing one accepted episodic memory from the demo chat and a Delete memory button.
  - file: settings.png
    alt: The Settings tab with a preferred name, three text sizes and a high-contrast switch, all with large tap targets.
---

## What it is

Briefly is an elder-focused mobile app that Nam designed and built across mobile, backend and infrastructure. It has four tabs: Today, Chat, Memory and Settings.

- **Version 1:** curated Australian news, short summaries, an elder-friendly Today screen and read-aloud narration.
- **Version 2:** sign-in, a moderated text companion, long-term memory the user reviews, private read-aloud of the assistant's replies, and accessibility settings: large text and tap targets, contrast and speech speed.
- **Version 3:** a feature-gated push-to-talk voice prototype, with 30-second turns, that goes through the same safety and memory path as text chat.

## How it is built

- **Mobile:** an Expo React Native app, tested on a physical iPhone with VoiceOver only.
- **Backend:** FastAPI with SQLAlchemy and Alembic on PostgreSQL with pgvector. OpenAI models handle the chat, moderation, transcription and embeddings; Amazon Polly handles narration.
- **Authentication:** Amazon Cognito with the authorization-code flow and PKCE on mobile.
- **Infrastructure:** a continuous, low-cost single-node AWS staging environment written in Terraform, with deployment through SSM and no SSH. A single local validation script runs the whole gate: backend tests against a disposable PostgreSQL/pgvector database, mobile tests, type checks and lint, and infrastructure checks.

## Engineering decisions worth asking about

- **Memory the user controls.** One structured model call produces both the reply and any proposed memories. A proposal must quote evidence from the user's current message, and nothing is saved until the user accepts it. Accepted items get a 256-dimension embedding for retrieval. Raw chat and rejected proposals expire, and hidden chat and safety records are kept for 30 days. Saving automatically was rejected because it removed consent. Retrieving from raw transcripts was rejected because it kept too much data. A second extraction call was rejected because it added latency and cost and could disagree with the reply.
- **Accessibility as an acceptance test.** Releases are checked by a full VoiceOver-only walkthrough on a physical iPhone, not just in the simulator.
- **Gated live actions.** Local tests never touch AWS or OpenAI. Deploying, widening the allowed model list or making live provider calls each needs explicit approval.
- **Debugging from metadata only.** When a voice session failed to close during a rehearsal, Nam traced the cause from content-free API access logs (method, path, status and time), without reading any captions, audio or transcripts. The cause was a sign-out race that cleared credentials before the session's end request was sent.

## Status

All three versions are complete, with a full local validation gate (377 backend and 67 mobile tests on the last full run). In an end-to-end rehearsal on a physical iPhone, three of five tasks passed. Fixes for the other two are being retested before a small pilot.
