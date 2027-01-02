# Your first workspace

[Install the app](INSTALL.md) and open the desktop or run `supermedicine web`. The interface uses Simplified Chinese. These steps use a small text file so you can check the result without connecting a model.

## Create a local collection

Create a text file named `example.txt` with the following sentence.

> The example contains six observations and one missing value.

Open **工作区**, create a workspace named `reading` and switch to **论文库**. Import the file. Search for `observations`, select the result and save an evidence collection. Open the collection, follow the citation and verify that page 1 contains the original sentence.

## Ask a question

Choose a provider and model in **设置 → 模型服务**. For native Ollama, select the Ollama preset and enter an installed model name from `ollama list`. The default address is `http://127.0.0.1:11434`. For an OpenAI-compatible service, use the address it advertises, such as `http://127.0.0.1:1234/v1`.

Select the sentence, choose **引用选文** and ask how many observations were reported. Follow the answer's source back to the text. Enter `/new` to start another conversation, then `/chats` to find the first answer again.

Use `/context` to inspect the history budget. To keep the whole exchange, use `/export` before leaving the session. Save a shorter finding in **研究笔记** and leave it private to the workspace.

## Cross-check in the terminal

```sh
supermedicine -w reading paper list
supermedicine -w reading paper search observations
supermedicine -w reading collection list
supermedicine -w reading experience list
```

If a workspace is missing, check the startup arguments and `SM_DATA_DIR`. Close the app and run `supermedicine diagnose data --data-dir PATH` to [check the original directory](INSTALL.md#backup) without creating any files.

[More examples](../examples/README.md) · [Chinese workbench guide](WEB.md)
