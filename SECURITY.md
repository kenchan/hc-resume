# Security and data handling

This tool executes an agent in the user's own terminal with that user's normal
permissions. It is not a sandbox. Resuming an agent loads that agent's configured
hooks, MCP servers and project settings, as a manual resume would.

Recovery records contain session IDs, transcript paths, working directories and
process identities. They are private local files, not uploaded. Installer backups
may contain existing agent settings; keep them private and outside the repository.

Records select only explicitly registered adapters. They hold the absolute
executable the agent was started as and the adapter's own configuration
variables, never arguments or shell commands. Adapter code validates transcript
location/identity and builds argv without a shell. Original launch flags, including permission-bypass flags,
are not replayed. Existing agent configuration still applies.

The trusted boundary is the local user account and its files. Another process
with the same user's file access can modify configuration; this project does not
claim to protect against a compromised user account or filesystem.

When reporting a problem, use synthetic session IDs and a minimal reproduction.
Do not attach installer backups, credentials or conversation histories.
