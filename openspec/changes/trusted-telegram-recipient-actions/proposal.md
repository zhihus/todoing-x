# Trusted Telegram recipient actions

Status: parked (2026-12-26) — not scheduled, not implemented; kept active so that archiving does not sync unimplemented requirements into main specs

## Why

Reminder delivery supports opaque recipients, but there is no safe way to bind a Telegram account to a Todoing recipient or accept authenticated user actions. A caller-supplied Telegram ID is not proof of identity.

## Scope

Add an opt-in integration boundary for Telegram recipient linking and reminder actions. The Telegram adapter authenticates Telegram callbacks; Todoing validates a one-time link challenge and delivery-scoped action capability before recording an action.

Todoing remains provider-neutral: Telegram Bot API calls, webhook hosting and Telegram UI stay in the external adapter. No public network listener is added to Todoing.

## Non-goals

- General user accounts, passwords, roles or a permission matrix.
- Todoing hosting or operating a Telegram bot.
- Trusting a raw Telegram ID or actor label supplied in an API request.
- Changing recurrence rules when a reminder is snoozed.
- Merging this work into PR #79 without separate verification.
