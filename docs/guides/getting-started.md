# Getting Started

This guide takes a new contributor from a clean checkout to a working local
workspace. For installation variants and release artifacts, see
[INSTALL.md](INSTALL.md).

## 1. Install

```bash
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m pip install -e .
npm ci
python install.py
```

Check the install:

```bash
supermedicine status
supermedicine diagnose
```

## 2. Configure an LLM Provider

Set `OPENAI_API_KEY` in the environment before starting the application.
Only the variable name is saved when you use `--api-key-env`.

Add or switch providers with the CLI:

```bash
supermedicine llm add openai \
  --api-format openai \
  --base-url https://api.openai.com/v1 \
  --api-key-env OPENAI_API_KEY \
  --model gpt-4o-mini \
  --set-current

supermedicine llm list
```

To adjust an existing provider without re-entering credentials:

```bash
supermedicine llm add openai --timeout 60 --max-tokens 2048 --temperature 0.3
supermedicine llm show openai
```

Timeout is in seconds and must be positive. The output limit is a positive
integer; Responses requests send it as `max_output_tokens`. Temperature ranges
from 0 to 2 (0 to 1 for Anthropic). Optional `--top-p` must be greater than
0 and at most 1. Choose settings supported by your model. Omitted settings
are retained for the same endpoint. When changing the base URL, supply the
model and credential reference again. An interrupted or length-limited reply
is not a completed answer.

In OpenTUI, add a new provider in the LLM page with
`add:demo https://api.example.com/v1 model DEMO_API_KEY max_tokens=2048 timeout=60`.
Replace the example values first. The optional fields are `api_format`,
`timeout`, `temperature`, `top_p` and `max_tokens`; never paste a secret here.

## 3. Create a Workspace

```bash
supermedicine workspace init --workspace demo --name "Demo Workspace"
supermedicine workspace list
supermedicine workspace show --workspace demo
```

Workspace commands use explicit ids. SuperMedicine does not silently reuse a
recent TUI workspace for CLI operations.

## 4. Import a Paper

```bash
supermedicine paper import ./paper.pdf --workspace demo --title "Paper Title"
supermedicine paper search "systematic review" --source pubmed
supermedicine paper import-online 12345678 --source pubmed --workspace demo
supermedicine paper list --workspace demo
```

Paper import preserves the source and copies it into the workspace. A copied
paper is not automatically searchable: review its index status and warnings.
A PDF with no extractable text needs OCR before it can contribute evidence.

To remove a workspace copy, its metadata and local retrieval records, use
`supermedicine paper delete PAPER_ID --workspace demo --confirm PAPER_ID`.
Replace both occurrences with the same full ID from the paper list. The
original file outside the workspace is not deleted.

For custom indexing, set `rag.chunk_size` (default 1200 characters) and
`rag.chunk_overlap` (default 150) before importing. Overlap must be at least
zero and smaller than the chunk size. At query time, `rag.top_k` limits the
combined number of sources (default 6), and `rag.max_context_chars` limits
their combined snippet length (default 12000). Local results take priority.
Multi-agent mode requires `agents.max_steps` of at least 4. The initial
dispatch does not consume a retry; `agents.max_retries` limits explicit
retries of failed dispatches, not automatic repeats.

For a grounded answer, select the same workspace in GUI or OpenTUI, then ask
for a summary with source titles and page numbers. Open the cited pages to
verify the claims. If the workspace has no relevant evidence, do not treat an
answer as a source. Configured remote providers may receive retrieved excerpts;
use approved providers and do not import sensitive research data unless its
handling is authorized. External enrichment requires explicit confirmation
where implemented.

## 5. Record Experience

```bash
supermedicine experience suggest --workspace demo --summary "Keep prompts short"
supermedicine experience add \
  --workspace demo \
  --scope workspace \
  --title "Prompt note" \
  --summary "Keep prompts short" \
  --confirm
```

Experience records store confirmed summaries, not raw conversations.

## 6. Use Tools

```bash
supermedicine tool scan --language python
supermedicine tool add --workspace demo --select 1
supermedicine tool list --workspace demo
```

Tools are imported into the workspace before use.

Use an explicit plugin/action when executing deterministic statistics. A chat
question that merely mentions a t-test is not an instruction to run it.
Pass the actual sample in JSON (or use `--params-file`); missing input is an
error. The opt-in `{"demo":true}` output is labelled as sample data and must not
be used as a research result.

```bash
supermedicine run "Welch t-test" --plugin python-stats --action stats.ttest --params-json '{"group1":[1,2,3],"group2":[4,5,6]}' --workspace demo
```

Numerical tests do not establish that a method is appropriate for the study
design or that its assumptions are met.

## 7. Open the Primary Interfaces

```bash
supermedicine tui --dry-run
supermedicine tui
```

Installed Windows releases also provide `SuperMedicineGUI.exe`.

The interactive TUI requires Bun and the locked npm dependency installed by
`npm ci`. In its papers page, enter `search:关键词` (PubMed) or
`search:crossref:关键词`. Select a candidate with Tab and press Enter to import.
Select the same workspace before opening chat.

## Operational Checks

```bash
supermedicine permission status
supermedicine log location
supermedicine experiment list
```

## Next Reading

- [Installation guide](INSTALL.md)
- [Architecture](../architecture/ARCHITECTURE.md)
- [API reference](../api/README.md)
- [Examples](../examples/README.md)
