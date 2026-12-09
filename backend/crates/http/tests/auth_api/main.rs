//! End-to-end API tests: real router, real PostgreSQL, real Argon2id.
//! Requires `DATABASE_URL` (see README "Local services").

// All topics live in one test binary so they share a single link step.

mod accounts;
mod admin;
mod communities;
mod conversations;
mod credentials;
mod harness;
mod messages;
mod profiles;
mod requests;
mod sessions;
mod websocket;
