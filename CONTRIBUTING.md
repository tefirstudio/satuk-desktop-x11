# Contributing to Satuk Desktop

Read the repository scope and acceptance criteria before changing behavior. Describe the user workflow and propose a test. Use issues for public discussion and the security policy for private reports.

## Workflow

Use a short-lived branch from current main. Make small English commits and open a focused pull request. Never force push or overwrite another contributor's work. Keep code, identifiers, default strings and documentation in English. Use lowercase module names without underscores. Put explanations in documentation and keep code free of comments. Preserve GitHub-required file names.

Write first-party implementation code in Rust. Use shell for automation and TOML for configuration. Keep system dependencies explicit. Avoid a separate daemon for every feature. Match the desktop language, include Turkish and English resources and support keyboard-only use.

## Verification

Run `bash scripts/check.sh` from the repository root with Bash and Git. For Rust work use stable Rust with rustfmt and Clippy, commit a lockfile and test with locked dependencies. Declare native packages and add them to CI before enabling a new backend. Reproduce failures before fixing them and keep the regression test.

Show test evidence for both Wayland and native X11 where relevant. Identify untested backends, describe performance impact and remove personal details from evidence. Do not count a structural check as a working session.

## Integration

Change components in their source repositories. The suite imports complete trees from their main branches and records both the commit and tree hash. Do not manually edit imported files. Coordinate changes to shared interfaces with consumers. Keep unrelated application repositories separate.

License selection is pending. Do not submit assets or code without appropriate rights.
