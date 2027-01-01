# Your first evidence check

[Install first](INSTALL.md) · [中文界面指南](WEB.md) · [More examples](../examples/README.md)

## 1. Import a source

Use a PDF with selectable text, a UTF-8 `.txt` file or Markdown. The original stays in place. The workspace stores a copy, metadata and a search index.

```sh
supermedicine workspace init --workspace demo --name "Demo library"
supermedicine paper import ./paper.pdf --workspace demo --title "Reading sample"
supermedicine paper list --workspace demo
```

| Import status | What to do |
| --- | --- |
| `imported` | Check warnings: some PDF pages may still lack text. |
| `ocr_required` | Provide a searchable version; an image-only PDF has no extractable evidence. |
| `not_indexed` | The copy is stored, but the format is not searchable. |
| `imported_with_index_error` | Check the original, storage and settings; reimport after fixing the cause. |

The CLI needs an explicit `--workspace`; it does not adopt the last TUI selection. To remove an imported copy, use `supermedicine paper delete PAPER_ID --workspace demo --confirm PAPER_ID` with the same full ID twice. This also removes its metadata and indexed chunks, not the original.

## 2. Configure generation

Set the provider's key in the environment **before** starting the app. Substitute a permitted endpoint and model. This example stores an environment variable **name**, not its value.

```sh
supermedicine llm add demo --api-format openai --base-url https://api.example.com/v1 --api-key-env DEMO_API_KEY --model demo-model --set-current
supermedicine llm show demo
supermedicine llm add demo --timeout 60 --max-tokens 2048 --temperature 0.3
```

At the same endpoint, omitted fields retain their values. For a new endpoint, set the model and credential reference again. Timeout is positive seconds; output tokens must be a positive integer. Temperature is 0–2 (Anthropic: 0–1); optional `--top-p` is greater than 0 and at most 1. Use only parameters your model accepts.

## 3. Check the answer

```sh
supermedicine run "Use only workspace evidence about the study population. Cite the source and page." --workspace demo
```

Open the cited page and compare the passage with the answer. If the app reports insufficient evidence, check the workspace and indexing status. Retry interrupted requests. Before sending a question to a remote model, confirm that you can share the question and matching excerpts with that provider.

## 4. Tune retrieval

In the active `.supermedicine/config.yaml`, merge these settings into `rag`. Do not replace other configuration sections.

```yaml
rag:
  provider: local
  top_k: 6
  min_score: 0.05
  max_context_chars: 12000
  chunk_size: 1200
  chunk_overlap: 150
```

- `top_k` caps the number of sources and `max_context_chars` caps their combined excerpt length. Scores are ranking aids, not probabilities.
- Overlap must be nonnegative and smaller than the chunk size. Reimport the same file to apply changed chunk settings.
- `hybrid` or `pubmed` adds permission-checked PubMed retrieval after local search. `timeout_seconds` is 1–120 (default 10). On external failure, `external_fallback: local_only` reports degraded retrieval; `error` stops generation. Explicit local-only questions skip the external lookup.

Use `supermedicine diagnose` to inspect configuration and `supermedicine permission status` to review access. For keyboard controls, see the [interface guide](WEB.md).
