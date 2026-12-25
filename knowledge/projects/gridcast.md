---
title: GridCast-AU
summary: A production-style forecasting system for Victoria's electricity market. It forecasts demand and price, gives calibrated uncertainty, detects anomalies and serves the results through an API, and every result is judged against criteria written before it existed.
tagline: Forecasts Victoria's electricity demand 24 hours ahead, and says how sure it is.
highlights:
  - value: "37%"
    label: "lower error than the best baseline, on a year held back until the end"
  - value: "79.69%"
    label: "of real outcomes landed inside its 80% prediction intervals"
  - value: "265 of 265"
    label: "lead times from 2 to 24 hours where it beat the best baseline"
stack: [Python, PostgreSQL, LightGBM, scikit-learn, SHAP, FastAPI, Streamlit, Docker Compose, Alembic, pandera, uv]
links:
  repo: https://github.com/knam2609/gridcast-au
  demo: https://gridcast-au.streamlit.app
featured: true
status: Milestones 1–6 of 7 complete (as of December 2026). The dashboard is public, and sleeps when idle (one click wakes it). Live data (milestone 7) is being built.
snapshots:
  - file: holdout-mae-by-lead.png
    alt: Line chart of mean absolute error by forecast lead time on the holdout year. The LightGBM model with forecast temperature has the lowest error at almost every lead time, far below the persistence and daily-naive baselines.
  - file: holdout-interval-coverage.png
    alt: Line chart of 80% prediction-interval coverage by lead time on the holdout year. Conformalised quantile regression stays close to 80% at every lead time, while raw quantile regression under-covers at about 70%.
---

## What it is

GridCast-AU is a data-science system for Australia's National Electricity Market (NEM), starting with Victoria. Nam built it end to end. It ingests official AEMO market data and archived weather forecasts into PostgreSQL, checks data quality, and forecasts regional electricity demand and wholesale spot price 24 hours ahead. It adds prediction intervals, anomaly detection with a stated false-alarm rate, and SHAP explanations, and serves all of it through a read-only HTTP API.

It answers five questions for Victoria: what demand will be over the next 24 hours, what prices will be, how uncertain those forecasts are, when the market is behaving abnormally, and which conditions are associated with unusually high demand or price.

## How it is built

- **Data:** five years of AEMO 5-minute data (October 2021 to September 2026, 525,888 Victorian intervals), Open-Meteo archived GFS weather forecasts for five population-weighted sites, and AEMO's own forecasts, used only as a benchmark and never as a model input.
- **Pipeline:** a streaming parser for AEMO's MMS files, pandera schema validation, 27 SQL data-quality checks, and PostgreSQL 17 with Alembic migrations written in plain SQL.
- **Forecasting:** LightGBM and ridge regression, with four fits per model (one per lead-time band), retrained every three months in a walk-forward backtest. Forecasts are issued every 30 minutes for the next 288 five-minute intervals.
- **Uncertainty:** conformalised quantile regression (CQR) on quantile LightGBM.
- **Anomalies:** six detectors with rolling conformal p-values, merged into events with fact-only evidence.
- **Serving:** FastAPI in Docker Compose with typed responses, a committed OpenAPI contract and a read-only database engine.
- **Dashboard:** a public Streamlit app that replays eight two-day windows of the archive from a recorded snapshot of the API. It shows what was known at each moment, with what happened afterwards in a separately labelled layer.
- **Tooling:** uv, Python 3.12, ruff, mypy, pytest with hypothesis, structlog and a typer CLI.

## Results

All figures come from the project's generated reports. The holdout year (October 2025 to September 2026) was set aside before any model was built and scored once.

- **Demand forecasts:** on the holdout year, the headline LightGBM model's pooled mean absolute error (MAE) was 312.0 MW, against 493.9 MW for the best baseline, 37% lower. It beat the best baseline at every lead time from 2 to 24 hours (265 of 265).
- **Weather:** forecast temperature cut pooled error by 19.4% in development. On holdout days reaching 35 °C, the model's MAE was 443.1 MW, against 1,024.2 MW for the same model without weather.
- **Against the market operator:** AEMO's 30-minute pre-dispatch forecast is clearly more accurate beyond the first half-hour (185.7 vs 309.9 MW on the holdout). Against AEMO's 5-minute pre-dispatch, GridCast is slightly more accurate (5.2 MW lower MAE, with the confidence interval excluding zero).
- **Prediction intervals:** the 80% intervals covered 79.69% of holdout outcomes, and every one of the 288 lead times stayed between 79.24% and 80.51%.
- **Anomaly detection:** the revised detectors kept their alert budget on the unseen year (12 of 12 checks).
- **API:** it passed 6 of 6 pre-registered criteria on its first verification run. 63 million published rows were read back exactly. 80,640 sampled forecasts computed on macOS were rebuilt bit for bit in the Linux container, so there is no train/serve skew in the sample. The stored endpoints had a p95 latency of at most 23.5 ms.

## Engineering decisions worth asking about

- **Pre-registration.** Success criteria were written before any result existed, the configuration was frozen before the holdout, and the holdout code refuses to score twice. When a second development run was needed, it was disclosed and adopted under a rule written before its results.
- **Leakage safety.** At each forecast issue time, the model sees only data published by then. That includes the weather forecast run that had actually been published, not the latest one. Property tests check this.
- **A strict parser caught a wrong assumption.** AEMO's `APCFLAG` looked like a yes/no flag but is a 5-bit field. A lenient parser would have silently mislabelled 15 months of intervals. The schema now decodes each bit.
- **Time zones.** Victoria observes daylight saving but the market runs on fixed UTC+10. Mishandling this silently shifts every forecast by an hour for half the year.
- **Columns by name, never by position.** AEMO changed table versions three times during the period, and no code change was needed.

## Limitations and failures, stated in the project

- Accuracy dropped on the holdout year: pooled MAE rose 18.4%, mostly from a winter under-forecast. The holdout year was harder for every forecast.
- AEMO's 30-minute forecast beats the model at almost every half-hourly lead time. AEMO has information this model does not.
- One anomaly detector still misses the 90% detection bar for injected price spikes (88.5%), and sustained hour-long demand shifts are caught only about a third of the time.
- The explain endpoint returns about 1 MB per call and had a p95 of 427 ms, close to its 500 ms limit.
- The price model and live data are not finished yet. The public dashboard replays recorded data, not today's market.
