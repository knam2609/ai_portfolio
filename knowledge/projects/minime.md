---
title: MiniMe
summary: A small decoder-only language model (up to 49M parameters), trained from scratch to write in one person's voice, with a controlled study of how much general language ability that costs.
tagline: A small language model trained from scratch to write in one person's voice.
highlights:
  - value: "49M"
    label: "parameters in the final model"
  - value: "904M"
    label: "tokens of pretraining text"
  - value: "34 hours"
    label: "of GPU time in total, at no cost"
stack: [Python, PyTorch, Hugging Face tokenizers, Kaggle (T4 GPUs), Apple MPS]
links:
  repo: https://github.com/knam2609/minime
  page: https://knam2609.github.io/minime/
featured: false
status: Complete (October 2026). The model stays offline; a static showcase page shows the results and a few screened samples.
snapshots:
  - file: frontier.png
    alt: Two scatter plots, validation and sealed test split, of personal-voice loss against general-text loss for each training strategy. The final model sits on the frontier, trading a little general ability for a better voice fit.
---

## What it is

MiniMe asks a research question at a scale a student can afford: how much of a person's writing voice can a fixed, tiny compute budget buy, and what does that cost in general language ability? Nam trained small transformer language models from scratch, mixed in his own writing, and measured the trade-off. The deliverable is a Pareto frontier: style fidelity on one axis, general perplexity on the other, with each training strategy as a point on it.

The project states its ceiling up front. A model of 15–50M parameters trained from scratch learns voice: word choice, sentence rhythm, punctuation habits and register. It does not learn facts about a person's life, and it cannot hold a coherent multi-turn conversation.

## How it is built

- **Model:** one decoder-only transformer with every ablation as a config switch: RoPE or learned positions, SwiGLU or GELU, RMSNorm or LayerNorm. Sizes are 1.4M (tests), 17M (every experiment) and 49M (the final model). It uses weight tying and scaled residual initialisation. SwiGLU's width is corrected so that it has the same parameter count as GELU, so "SwiGLU is better" doesn't just mean "more parameters".
- **Training:** AdamW and a hybrid Muon optimiser, tested against PyTorch's own implementations. Tokens per optimiser step are fixed by config, not by device. Precision is chosen per GPU. Checkpoints hold every RNG stream and the data sampler's position, so a resumed run is indistinguishable from an uninterrupted one.
- **Data:** about 900M tokens of general text (FineWeb-Edu web text, Discord dialogue, permissively licensed Python), streamed from pinned dataset revisions. A byte-level BPE tokenizer of 16,384 tokens was frozen once and fingerprinted, and training refuses data tokenised differently.
- **Evaluation:** perplexity and bits per byte on fixed, hashed evaluation sets; stylometry (Burrows' Delta); an impersonation classifier (lower AUC means a better clone); degeneration metrics; BLiMP grammar pairs; and code syntax validity. The test split was sealed and read once, after the final model was chosen.
- **Compute:** 34.0 GPU-hours in total, at no cost, on Kaggle's free tier plus a laptop. The 49M flagship pretrained on 904M tokens in 8 h 39 min on one T4.

## Engineering decisions worth asking about

- **Measured noise before claims.** Seed noise was measured across four seed pairs, so a training change had to move validation loss by more than ±0.016 to count. Smaller effects are reported as "no detectable difference".
- **Splits by conversation, not by line.** Splitting personal chat by line puts the same conversation on both sides of the train/test boundary and inflates every style metric.
- **Tests that catch silent bugs.** A leaky causal mask makes the loss curve look better, so a test checks the fused attention against a textbook implementation. Before any GPU time is spent, a tiny model must memorise one batch.
- **A redaction scrubber tested in both directions:** it removes personal details, and it leaves numbers such as "loss 0.3384 after 200 steps" untouched.

## Privacy

The code is public, but the personal data is not. The personal corpus, the tokenizer trained on it and all model checkpoints are kept off GitHub. Only text Nam wrote was kept; everyone else's messages were dropped outright rather than redacted. Because a small model can reproduce its training text word for word, there is deliberately no live model or API: the showcase page is static, and its samples were drawn by code and passed a safety gate. A synthetic two-author dataset ships with the repository, so the whole pipeline can run without any personal data.

## Limitations stated in the project

- Voice without factual recall, and no reliable multi-turn coherence.
- Personal data alone overfits within about 2.1M tokens (about seven passes).
- A single-person corpus makes every finding an n = 1 case study.
- Mainly Vietnamese messages were excluded by design, so the model learns only English and code-switched writing.
