//! Security controls around the model (docs/PLAN.md, "Chat API"; Phase 3).
//!
//! - `turnstile`: the human check before a session starts.
//! - `limits`: rate limits, the generation gate and the request timeout.
//! - `input`: cleaning and limiting a visitor's message.
//! - `output`: checking the model's answer before any of it is shown.

pub mod input;
pub mod limits;
pub mod output;
pub mod turnstile;
