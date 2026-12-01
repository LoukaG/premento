# Agent session history

The Ask tab stores each conversation's agent session ID so users can resume an exact
conversation after ending it or restarting PRemento.

- Keep one durable directory per launch under the application data directory. It contains
  the original PR context, review, instructions, and an atomically written `session.json`.
- Save the PR key, provider configuration, model, original command options without the opening
  prompt, working directory, creation time, launch status, and native session ID.
- Assign Claude Code a UUID with `--session-id`. Discover Codex's generated ID from its native
  `session_meta` header using the launch's unique canonical working directory. Ignore other
  directories and subagent sessions; reject ambiguous matches. Remember the Codex home used.
- Load history and discover IDs in background threads. Persist newly found IDs, including when
  the terminal is hidden, and recover pending IDs when opening history after an app restart.
- Offer Resume, Resume in Terminal app, and Copy ID in a per-PR history list. Resume uses the
  saved provider and options, not the current picker. Keep Start new as a separate action.
- Resume retains the original context files and never re-sends the opening prompt. It invokes
  `claude --resume <id>` or `codex resume <id>` with the original options.
- Preserve older entries when a launch fails. Surface storage, capture and preparation errors;
  CLI-side failures remain visible in the terminal. Ignore stale embedded preparation results.
- Unsupported providers and custom commands that manage their own session selection remain
  launchable, with automatic resume unavailable. Legacy cache folders are left for manual CLI
  resume. Headless analyses and service-map jobs are outside this change.

Validation covers exact-ID commands and original options, persistence across reloads, delayed
Codex capture after restart, ambiguous and partial native metadata, concurrent preparation,
failed launches, and embedded/external terminal invocation with shell-sensitive paths.
