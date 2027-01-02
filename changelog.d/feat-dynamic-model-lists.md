### Added

- Settings → Providers → Refresh reads the ChatGPT, OpenCode and Cursor model lists again, and
  Claude takes an exact model id, such as `claude-opus-5-6`, beside its families.

### Changed

- Claude reviews run on the newest Opus, Sonnet or Haiku instead of a fixed version, so a new
  Claude model needs no OpenCodeReview update; the review shows the exact model that ran. A model
  chosen before, such as Opus 5.5, stays the one reviews run on until you pick another.
- Codex models and their efforts come from the Codex CLI's catalogue for your ChatGPT plan,
  read again every hour, so new models such as GPT-6.3 Astra show up without an update. A Codex
  model your plan no longer lists falls back to Codex default. With several ChatGPT accounts,
  reviews skip the ones whose plan lacks the chosen model.
- Update the Claude Code CLI to 2.1.358 and the Codex CLI to 0.180.0.
