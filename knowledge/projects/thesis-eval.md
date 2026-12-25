---
title: Nam's thesis (Comparability-Aware Scientific Synthesis with LLMs)
summary: Nam's Master's thesis at Monash University, supervised by Professor Wray Buntine. It studies how large language models can combine evidence from several scientific papers without overstating it, by comparing results only when the studies are comparable.
tagline: Can language models combine scientific papers without overstating the evidence?
highlights:
  - value: "4"
    label: "pipeline stages, from extracting claims to a qualified synthesis"
  - value: "4"
    label: "ways two claims can relate, from corroboration to conflict"
  - value: "3"
    label: "test domains: health informatics, robotics and NLP"
stack: [Python, Large language models, Evaluation design, NLP]
links: {}
featured: false
status: In progress (as of December 2026). The code and results are private until the thesis is submitted.
snapshots:
  - file: pipeline.svg
    alt: The thesis's staged pipeline. An evidence pack goes through claim extraction, cross-paper comparison, verification and qualified synthesis, with an evidence ledger and four relationship labels for each claim pair.
---

## What it is

Nam is writing his Master's thesis, "Comparability Aware Scientific Synthesis with Large Language Models", in the research stream of the Master of Data Science at Monash University. His supervisor is Professor Wray Buntine.

The thesis is about trustworthy use of language models for scientific evidence synthesis. When a model summarises what several papers found, it can overstate the evidence: it compares results from studies that aren't comparable, it counts the same result reported twice as two independent findings, and it drops the qualifications the original authors attached. The thesis aims to make every conclusion traceable to its evidence, and to keep those differences and qualifications in the final synthesis.

## Research design

- **Literature review.** Nam reviewed retrieval-augmented generation, claim verification, multi-agent debate and scientific evidence synthesis. He identified a testable gap in how current methods compare results across papers and handle repeated evidence.
- **A staged pipeline.** He designed an agentic pipeline with four stages: claim extraction, cross-paper comparison, verification and qualified synthesis. Structured records link each claim to its evidence span in the paper and to the conditions of the study.
- **An evidence ledger.** Repeated reports of the same result are grouped, so one result isn't counted as independent corroboration.
- **Relationship labels.** Each pair of claims from different papers is labelled as corroboration, a scope difference, a comparable conflict, or insufficient evidence.
- **Evaluation plan.** The evaluation covers three domains (health informatics, robotics and NLP), with expert annotations, baselines, ablations and controlled robustness tests. It measures unsupported claims, retained qualifications, token cost and latency.

## Why it is relevant to industry work

The thesis is applied LLM evaluation: grounding every statement in a source, measuring unsupported claims, and weighing answer quality against token cost and latency.

## What is not public

The thesis is in progress, so its code, data and results are private until it is submitted. This page is the public description. The diagram shows the design, not results.
