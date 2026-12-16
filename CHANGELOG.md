# Changelog

Public release labels can differ from Python package versions when the label
is not PEP 440-compatible. Current public/release label: **Beta0.5.0**. Current
Python package fallback version: **0.5.0b0**.

## [Unreleased]

- **Windows:** install into a separate directory, update unchanged files in place and share workspace state between desktop and CLI. Scripted installs and component removal are available from the installer EXE.
- **Search:** reuse local BM25 snapshots, validate retrieval settings and refresh chunks when import settings change.
- **Workspace tools:** preview parameterized commands, use real bundled runners and keep paired observations on the same source rows. Demo results are marked.
- **Guides:** follow the same install, first-run and maintenance steps in English and Chinese entry pages.

## [Beta0.5.0] - 2026-07-26

- Moved terminal interaction to OpenTUI 0.4.3 with an authenticated NDJSON bridge. Removed the Textual renderer. Added mouse, focus and scroll coverage.
- Shipped the desktop GUI, Chinese interface, Web workspace, tool and experiment routes, progress reporting and frozen GUI self-check.
- Made Harness and RAG required. Added lifecycle IDs, workspace PDF indexing, traceable BM25 context, explicit skip reasons and shared health checks.
- Defaulted to single-agent operation; optional collaboration uses the same permission and audit checks.

## [Beta0.4.2] - 2026-06-07

Packaged the Bun/OpenTUI 0.4.1 bridge, navigation shortcuts, lockfile and third-party notices. Python version: `0.4.2b0`.

## [Beta0.4.1] - 2026-05-31

Aligned interactive setup, standalone installer and application EXE layouts. Documented permission modes, preview-first generation, log location and follow behavior. Added checks for diagnostic redaction and workspace visibility. Python version: `0.4.1b0`.

## [Beta0.3.6] - 2026-05-29

Allowed custom providers, inferred API formats and explicit overrides. Added dashboard token usage and a dark terminal theme. Python version: `0.3.6b0`.

## [Beta0.3.5] - 2026-05-29

Added optional R/rpy2 survival analysis with explicit missing-dependency results, a Chinese Textual UI, CLI path guidance and adapter documentation. Python version: `0.3.5b0`.

## [0.1.0-beta] - 2026-05-22

Connected permissions, plugins, agent checkpoints, OpenCode and local Claude Code invocation to the standalone CLI. Added reporting checklists, citation formatting, statistics prototypes, bilingual TF-IDF retrieval, monitoring, environment overrides and CI. Fixed empty-index storage, plugin exports and installer references.

## [0.1.0-alpha] - 2026-05-22

Introduced the kernel, configuration, events, sessions, policies, agent orchestration, plugin interfaces, CLI, installation manifest and initial tests.
