# Read a paper and verify a citation

[Install SuperMedicine](INSTALL.md) · [中文操作指南](WEB.md) · [CLI examples](../examples/README.md)

## Start with a source you can check

Save this sentence as `sample.txt` in UTF-8. It gives you a question with two dates and a clear answer.

```text
A reading group met in June. The report was revised in July.
```

In the desktop or Web app, create a workspace with ID `demo`. Choose **论文库 → 导入论文**. In Rust, select the file. In Python, enter the full path on the computer running the service. Set the title to **Reading group**. Import the paper and check that both sentences appear on page 1.

For the CLI, use **one** of the following alternatives in the folder containing the sample. Each command names the workspace explicitly. The editions keep separate libraries.

### Rust on Windows

```powershell
.\SuperMedicineNative.exe workspace init -w demo --name "Demo library"
.\SuperMedicineNative.exe paper import .\sample.txt -w demo --title "Reading group"
.\SuperMedicineNative.exe paper list -w demo
.\SuperMedicineNative.exe paper search "revised" -w demo
```

Copy the paper ID from the list and replace `PAPER_ID` in `.\SuperMedicineNative.exe paper page PAPER_ID 1 -w demo`. The search above runs locally. Use `paper online` for PubMed or Crossref.

### Python compatibility edition

```sh
supermedicine workspace init --workspace demo --name "Demo library"
supermedicine paper import ./sample.txt --workspace demo --title "Reading group"
supermedicine paper list --workspace demo
```

Open the saved paper in the reader to inspect its text. In this edition, `paper search` sends terms to PubMed or Crossref.

## Check the import

| Status | Next step |
| --- | --- |
| `imported` | Check the text on the pages you plan to cite. Individual PDF pages may be blank. |
| `ocr_required` | Run OCR on the scanned document and import a copy with selectable text. |
| `not_indexed` | The library holds the record. Import a text-bearing file for full-text search. |
| `imported_with_index_error` | Review the warning, check the file and available storage, then import it again. |

For a local OpenAI-compatible model, choose the Ollama or LM Studio preset under model settings. Set the exact model name and check the endpoint preview. A loopback reverse proxy may use a custom port and path such as `http://127.0.0.1:8317/proxy/v1`. Leave the key blank only when the service permits it. A proxy may forward requests to an external provider.

The reader displays extracted text by page. Keep the source PDF for figures, page layout and tables.

<a id="model"></a>
## Connect a model

Open **设置 → 模型服务**. Choose the provider and API format, enter its endpoint and model name, then save and select the model. Review the [credential storage options](INSTALL.md#models-and-privacy) before saving a key.

In the Python edition, you can reference a key by its environment variable name. Set `DEMO_API_KEY` before starting the app. Replace the example address and model with values supplied by your provider.

```sh
supermedicine llm add demo --api-format openai --base-url https://api.example.com/v1 --api-key-env DEMO_API_KEY --model demo-model --set-current
supermedicine llm show demo
```

To update just the limits at the same endpoint, run `supermedicine llm add demo --timeout 60 --max-tokens 2048`. For a different endpoint, specify the model and key reference again. Use positive seconds for the timeout and a positive integer for the token limit. Temperature accepts 0–2 or 0–1 for Anthropic. Optional `--top-p` accepts values above 0 through 1.

## Verify the answer

1. Open **Reading group**. Select the second sentence and choose **引用选文**.
2. Ask “When was the report revised? Quote the sentence and cite the page.” Check the destination before sending. The service receives the question, paper excerpts, recent turns and any earlier summary. Use `/context` to check the history estimate, `/compact` to summarize now, or `/new` to start over. Automatic summarization at 80% of the history budget may incur an additional model charge. The Web and desktop apps also support `/find` and `/export`.
3. Follow the page link. The answer should say **July** and cite page **1**. June is the meeting date. Compare the quotation with the file.

For a question across the whole workspace, use **证据问答**. The Rust CLI equivalent is `.\SuperMedicineNative.exe run "When was the report revised? Cite the page." -w demo`. Add `--allow-remote` to authorize that request to a remote provider. In Python, use `supermedicine run "Use only workspace evidence. When was the report revised? Cite the page." --workspace demo`.

If evidence is missing, check the workspace, import status and extracted text. Retry an interrupted request after reconnecting. To remove the sample in either CLI, use `paper delete PAPER_ID --workspace demo --confirm PAPER_ID` with the same full ID twice. This removes the workspace copy, metadata and search entries. Your original file stays in place.

## Appearance and shortcuts

Open **设置 → 外观** to follow the system, choose a light or dark theme, change the accent and background colors, or select a local PNG, JPEG or WebP image up to 12 MiB. The opacity slider affects the background. Desktop preferences stay in the application data directory. Web preferences stay in the current browser for that address and port.

In **界面效果**, toggle acrylic panels, motion and automatic folding independently. Completed answers keep the conclusion in view. Expand an analysis heading to read the supporting text. Copy and export include folded sections.

Open **对话选项 → 快捷操作** for chat shortcuts. Use **更多** under an answer to edit the question, save a favorite or continue from that answer. In either terminal UI, press F2 to toggle progress details. Press Ctrl+T or enter `/theme` to adjust colors. Try `/theme accent #3673C9` or `/theme reset`. The terminal emulator controls wallpaper and window transparency.

Use `status --verbose` for a detailed status report or `run --json` for structured results. Set `NO_COLOR=1` to disable CLI colors.

## Tune Python retrieval

Merge these keys into the `rag` section of the active `.supermedicine/config.yaml`. Keep your other settings.

```yaml
rag:
  provider: local
  top_k: 6
  min_score: 0.05
  max_context_chars: 12000
  chunk_size: 1200
  chunk_overlap: 150
```

- `top_k` limits the number of matches and `max_context_chars` limits the combined excerpt length. `min_score` filters matches by ranking score.
- Set `chunk_overlap` to a nonnegative value below `chunk_size`. Reimport the source to apply new chunk settings.
- `hybrid` and `pubmed` can query PubMed after local retrieval if permissions allow it. An explicit local-only question skips that lookup. Set `timeout_seconds` to 1–120 seconds, with a default of 10. On failure, `external_fallback: local_only` continues with a warning and `external_fallback: error` stops the request.

Inspect the active configuration with `supermedicine diagnose` and review access with `supermedicine permission status`.
