---
title: VN-Index Forecasting Dashboard
summary: A benchmark of deep-learning and classical time-series models for short-term forecasting of the VN-Index, Vietnam's main stock market index, with optional global market indicators, a daily automated refresh and a Streamlit dashboard.
tagline: Can deep learning beat a simple baseline on Vietnam's stock index?
highlights:
  - value: "0"
    label: "deep models that consistently beat the simple baseline"
  - value: "4"
    label: "models compared: three neural, one classical"
  - value: "Daily"
    label: "automated data refresh and new forecasts"
stack: [Python, PyTorch, NeuralProphet, statsmodels, pandas, Streamlit, GitHub Actions, Render]
links:
  repo: https://github.com/knam2609/vn_index
  demo: https://vn-index.onrender.com/
featured: false
status: Live. The dashboard was redeployed in December 2026 and its forecasts refresh every day. The code is public.
snapshots:
  - file: dashboard.png
    alt: The live dashboard on 1 December 2026 with NeuralProphet selected. A chart compares actual and predicted VN-Index closes over the test window, above a table of errors against exponential smoothing and a two-day forecast.
---

## What it is

Nam built a benchmark of time-series models for forecasting the daily closing price of the VN-Index, with a live dashboard that updates every day. It is meant for investors, analysts and financial platforms that want daily updated forecasts.

## Models compared

- **LSTM:** sequence learning with memory cells.
- **Transformer:** an attention-based model adapted from NLP to financial forecasting.
- **NeuralProphet:** Facebook Prophet extended with deep learning.
- **Exponential smoothing:** a strong classical baseline.

Each model is judged on MAE and RMSE for the price level, and on directional accuracy: whether it correctly predicts an up or down move. Forecasts can be made with or without global market indicators as extra inputs: the S&P 500, Brent and WTI crude oil, gold, and the US dollar to Vietnamese dong exchange rate.

## How it works

- A scheduled GitHub Actions workflow runs every day. It scrapes VN-Index data from StockBiz, cleans it, runs the tests, precomputes every model's forecasts and saves them for the dashboard. The scraper was later made resilient to slow page loads.
- A Streamlit dashboard, deployed on Render, shows test-set prediction charts, a two-day-ahead forecast and a model comparison table.

## Results

The test window is the most recent 20 trading days, forecast two days ahead at a time, so the numbers change with every daily run. On the run of 1 December 2026:

| Model | MAE | RMSE | Directional accuracy |
|---|---|---|---|
| Exponential smoothing | 22.5 | 26.4 | 61% |
| NeuralProphet | 20.6 | 24.5 | 33% |
| LSTM | 23.1 | 34.9 | 56% |
| Transformer | 27.0 | 46.0 | 61% |

No deep model consistently beats the exponential-smoothing baseline. NeuralProphet had the lowest price error on this run but the worst directional accuracy, and earlier runs ranked the models differently. The dashboard shows each model next to the baseline for this reason.
