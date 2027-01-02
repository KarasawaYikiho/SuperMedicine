# Application boundaries

SuperMedicine is a Cargo workspace. The product crate owns the application and the local server. The UI crate compiles to WebAssembly. A separate Rust maintenance executable validates repository metadata, drives a headless browser and verifies distributions.

## Clients

| Client | Responsibility |
| --- | --- |
| CLI | Parse commands, read structured input, collect explicit consent and print results |
| Ratatui | Own terminal input, focus, wrapping and cancellation while services work in the background |
| Axum | Serve embedded resources and a loopback HTTP or authenticated HTTPS API |
| Browser | Render each workspace and keep separate drafts, branches, quotes and reading positions for its conversations and papers |
| Windows desktop | Bind a private listener, probe health, open WebView2 and close its service when the window exits |

The desktop window accepts a small set of messages from its own workbench document for draft state and exit. The WebView has no general-purpose filesystem or command bridge. Only the standalone loopback HTTP server can opt into browser shutdown.

The HTTPS server validates the certificate and key pair before binding a specific IP. Rustls limits incoming handshakes to 32 at once and expires each after five seconds. The server keeps the digest of the access token. The browser stores its token in memory and checks the session again after reading response bodies. A new login cannot replay a write from an earlier session. The protected router omits local administration and shutdown routes.

## Application services

The reader fetches a versioned text page and, for PDF layout, a local PNG. A single-use Rust child receives the checked original over a pipe, compares the page objects seen by both parsers and renders one page. The parent limits concurrency to one preview, checks the workspace and import again before replying, and stops the child on cancellation or after ten seconds. The worker limits Rust heap allocations to 256 MiB and output to two million pixels. Only the text index supplies search, selected quotes and model evidence.

The application resolves the current workspace and model, retrieves local evidence, checks permissions and records the outcome. The library owns documents, page text, per-workspace search, evidence collections, notes and revisioned forms. The research service owns provider selection, consent checks, model calls, checkpoints and retrieval review.

The browser and the service compile the same Rust parser from `shared/endpoint.rs`. Each checks the normalized target against its own URL implementation. Provider edits keep the revision originally opened by the user. Updates, selection and deletion check that revision in the same transaction as the write. A damaged route can be replaced without displaying it or reusing a credential.

The gateway reader accepts complete JSON and validated sequences of SSE or NDJSON events. Interactive clients request native Ollama streaming over loopback. The first response chunk updates progress. Completion and citation checks still precede all answer text. The HTTP client never retries a model POST automatically.

The Markdown renderer converts bounded LaTeX expressions into MathML in the browser. It validates element names, attributes and nesting before constructing the nodes. Unsupported expressions, original code and exported Markdown retain their source text.

Native analytics consume structured values. The same implementations serve CLI, Web and desktop requests. A registered tool has a fixed identifier and a typed input contract. External tools are reviewed and imported as manifest and script snapshots. Execution is a separate local CLI decision tied to a specific invocation.

The Ollama model list loads on request. Initial setup uses the standard loopback address. A saved service supplies its own address and revision. The request carries no credentials and follows no redirects. The server rechecks the profile and permissions before returning names. The browser and terminal share model name validation and size labels.

## Local state

| Store | Contents and checks |
| --- | --- |
| `library.sqlite3` | Workspaces, originals, indexes, reading bookmarks, saved conversations, notes, form versions, tool selections and preferences. Mutations recheck the workspace instance inside transactions. |
| `research.sqlite3` | Provider profiles, run identities, attempts, checkpoints and events. Network requests run outside database write transactions. |
| Process memory | Active streams, bounded conversation cursors, draft state and temporary grants. Expired or mismatched cursors require a fresh conversation. |
| Client preferences | Browser settings use client storage. Desktop appearance is saved through a dedicated local service. The terminal restores a stable page and valid workspace instance. |

Changing the display name of a workspace does not grant access to another instance. Recreating the same ID produces a new instance. The migration reader verifies originals, metadata and legacy journal snapshots before committing an imported workspace.

Offline inspection and backup run before normal application startup. They check the database identities, schemas, integrity and counts on bounded memory copies. Export rebuilds the two images after removing saved model keys and resetting path permissions. Restore verifies a separately recorded manifest digest, writes to a private sibling directory and publishes it only at an unused destination. The application keeps its current data directory.

Saved model credentials use the current Windows account or an independent Unix key file. Each protected value is bound to the provider, endpoint, protocol and revision. A locked credential blocks model requests. A profile intentionally created without a key can still use a local model. Environment profiles remain temporary until the user requests an explicit import.

Saving a conversation creates a read-only record bound to the workspace instance. The first save creates the archive table. A single write transaction checks the count and byte limits and inserts the record. The native client and WebAssembly share the same public fields and Markdown exporter. Branches refer to earlier turn numbers. A saved record cannot resume a model session or enter retrieval.

Bookmarks store a paper reference, page, byte range and digest. Rebuilding page rows preserves these references. The reader verifies the text again before showing an excerpt. Deleting the paper removes its bookmarks. A cancelled Web import can stop during parsing or before the transaction claims the write. Once claimed, the original and its index commit together.

## Resource boundary

The build compiles `supermedicine-ui` for `wasm32-unknown-unknown` in a separate Cargo target directory. wasm-bindgen generates browser bindings. Rust embeds the module, bootstrap, style sheets, HTML and template data into the application. There is no runtime source directory to host or compile.

[Request lifecycle](runtime-pipeline.md) · [Public API](../api/README.md) · [Distribution](release-architecture.md)
