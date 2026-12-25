---
title: edge_royale
summary: A single-player, real-time card-battle game in the browser, built on a deterministic simulation. The opponent, Edger, is a neural policy of about 37,000 parameters, trained offline and run inside the page.
tagline: A real-time card-battle game against a neural network small enough to run in the page.
highlights:
  - value: "0.935"
    label: "score against the rule-based bot; the previous version scored 0.520"
  - value: "1.40 ms"
    label: "to choose a move (95th percentile), inside the browser"
  - value: "10,000"
    label: "test games with zero illegal actions"
stack: [JavaScript, Node.js, PyTorch, Python, Parquet, "AWS (CloudFormation, EC2, S3)", GitHub Actions, Playwright]
links:
  repo: https://github.com/knam2609/edge_royale
featured: true
status: Playable locally from the repository; this site shows it through snapshots. The current Edger model was promoted to the game in November 2026.
snapshots:
  - file: match.png
    alt: A match in progress against Edger. The six-tower arena is split by a river with two bridges, troops are crossing the right bridge, and the player's hand of four cards and elixir bar are at the bottom.
---

## What it is

edge_royale is a lightweight browser game inspired by real-time card-battle games. Nam built it. A human player faces one AI opponent, Edger, on a six-tower arena with one fixed eight-card deck. The game runs on a deterministic simulation, so any match can be replayed exactly from its seed and inputs. After a match a player can export a replay file with no identifying information. Nothing is uploaded automatically.

The project is mostly about the opponent: how to train a small neural policy that plays well, runs in the browser in a few milliseconds, and is promoted only when it provably beats the bot it replaces.

## How Edger works

- **Model:** a masked, autoregressive policy that chooses a card, then a placement on the grid, then a delay of 1 to 200 ticks. It observes the board as a 32×18×24 grid of entity and effect channels plus 104 global features. It has about 37,000 parameters, under limits of 50,000 parameters and 1 MB. It plays deterministically, with no handcrafted heuristic layered on top.
- **Runtime:** the trained model is exported to JavaScript and runs synchronously in the browser. Its p95 decision time is 1.40 ms, against a 5 ms budget. The exported model matches the PyTorch model to a maximum logit difference of 1.9e-6.
- **Training recipe:** behaviour cloning from matches played by a frozen heuristic bot, then reinforcement-learning fine-tuning with a potential-based reward, against the previous live model and the heuristic, with rollouts refreshed every 64 games. Each element of the recipe was chosen by a comparison frozen before it ran.
- **Data and cloud pipeline:** a resumable collector produces paired matches with a checksummed receipt per match, and a GitHub Actions workflow runs a 10,000-match collection as ten resumable shards on S3. Training caches are bounded-memory Parquet files. The AWS infrastructure is CloudFormation: an encrypted, versioned private bucket, a GitHub OIDC role limited to `main`, and SSM-only compute with no access keys, inbound ports or SSH. Nam kept it inside a small monthly budget.

## Results

The promoted model was selected from 12 independent training runs by a rule frozen in advance. It then had one attempt at the full evaluation, on a fresh seed checked against a ledger of about 282,000 earlier seeds so that no evaluation match had been seen in training.

- Against the previous live Edger: 0.900 score over 800 games (paired-bootstrap lower bound 0.880).
- Against the frozen heuristic bot: 0.935, where the previous Edger scored 0.520.
- Against weak baselines: random 1.000, aggressive 0.910, defender 1.000.
- Safety: 10,000 games with zero illegal actions, plus 100 replay checks.

## Engineering decisions worth asking about

- **Promotion is gated and separate from training.** A model reaches the live game only after passing parity, timing, size, safety, match and browser gates and then getting a separate human sign-off. Diagnostic models are labelled not promotable, and both the evaluator and the promotion command refuse them.
- **Seed hygiene.** Reconstructing earlier schedules showed that the old evaluation schedule contained all 500 match seeds of an earlier training run, so it was replaced before the candidate campaign.
- **Reproducibility.** Collection refuses to run on a dirty worktree. Every artifact is bound to a git commit and SHA-256 checksums, and the campaign directory was frozen before any output.

## Limitations stated in the project

- The current Edger plays its five cheap troops well but almost never plays Giant or Arrows and never casts Fireball. It captured none of 614 lethal Fireball opportunities. These tactical measures are reported for review, not used as gates, and the weakness was expected and accepted at promotion.
- Behaviour cloning on the full 10,000-match corpus, and longer training, have not been measured yet.
