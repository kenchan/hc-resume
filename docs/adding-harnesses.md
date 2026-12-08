# Adding an agent harness

`src/runtime.rs` owns terminal identity, settling and recovery
claiming. `src/store.rs` owns durable persistence. `src/harness.rs` owns the
explicit `Harness` enum and its behavior. No record can load an external module
or provide a command to execute.

Add a variant and implement its parse/name, recorded environment variables
(the first selects its configuration home), hook filename,
process ownership, interactive-mode detection, transcript validation, exact
resume argv, hook filtering and nested-process policy. `fresh_start()` and
`accepts_hook()` keep these policies out of the recovery engine. Add the name
to the CLI's default install list and harness listing when appropriate.

Current IDs are UUIDs and current hook settings use
`hooks.SessionStart[].hooks[]`. A harness with different IDs or hook formats
needs its own adapter validation/installation support; adding a name alone is
not enough. Hook input is normalized stdin JSON: `hook_event_name`, `session_id`,
`transcript_path`, and `cwd`.

Never select the latest conversation in a folder. Use exact IDs and validated
transcripts, reject paths outside the agent's home (including symlinks), and
build argv directly instead of interpolating a shell command. Do not carry
prompts or permission-bypass flags into a recovery command.

Add tests for native/wrapper launchers, rejected batch modes, transcript identity,
pending writes, nested hooks, exact resume argv, and hooks under the recovery
wrapper. Start from `tests/spec.rs` and the Claude integration fixture. Document
real-agent/reboot verification separately from fixture results.
