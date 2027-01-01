#!/usr/bin/env python3
"""Python UMAP dimensionality reduction workspace tool."""

from __future__ import annotations

import argparse
import importlib.util
import inspect
import json
import sys
from pathlib import Path


def missing(packages: list[str]) -> list[str]:
    return [pkg for pkg in packages if importlib.util.find_spec(pkg) is None]


def main() -> int:
    parser = argparse.ArgumentParser(description="SuperMedicine Python UMAP tool")
    parser.add_argument("--input", default=None, help="CSV/TSV data matrix path")
    parser.add_argument("--output", default=None, help="Output JSON or PNG path")
    parser.add_argument("--tool-kind", choices=["umap"], default="umap")
    parser.add_argument("--check-deps", action="store_true")
    parser.add_argument("--n-components", type=int, default=2, help="Number of UMAP dimensions")
    parser.add_argument("--n-neighbors", type=int, default=15, help="Number of neighbors for UMAP")
    parser.add_argument("--seed", type=int, default=42, help="Random seed for repeatable embeddings")
    args = parser.parse_args()

    required = ["numpy", "pandas", "matplotlib", "umap"]
    if args.check_deps:
        unavailable = missing(required)
        if unavailable:
            print(json.dumps({"status": "missing", "packages": unavailable}))
            return 2
        # A package may be present but unusable because of a missing dependency
        # or incompatible binary. Exercise imports only for this explicit check.
        for package in required:
            try:
                loaded = importlib.import_module(package)
                if package == "umap" and not callable(getattr(loaded, "UMAP", None)):
                    raise ImportError("Missing required API")
            except Exception as exc:
                print(json.dumps({"status": "error", "package": package,
                                  "error": f"Import failed ({type(exc).__name__})"}))
                return 2
        print(json.dumps({"status": "ok", "packages": required}))
        return 0

    unavailable = missing(required)
    if unavailable:
        print(
            f"Missing optional Python dependencies: {', '.join(unavailable)}",
            file=sys.stderr,
        )
        print("Install them before running this tool.", file=sys.stderr)
        return 2

    try:
        import numpy as np
        import pandas as pd

        if args.input:
            input_path = Path(args.input)
            if not input_path.is_file():
                raise FileNotFoundError(f"input file not found: {args.input}")
            sep = "\t" if input_path.suffix.lower() in (".tsv", ".tab") else ","
            df = pd.read_csv(input_path, sep=sep)
        else:
            df = pd.DataFrame(
                np.random.default_rng(42).standard_normal((20, 5)),
                columns=[f"feature_{i}" for i in range(5)],
                index=[f"sample_{i}" for i in range(20)],
            )

        numeric_df = df.select_dtypes(include="number")
        if numeric_df.empty:
            raise ValueError("no numeric columns found for UMAP")
        matrix = numeric_df.to_numpy(dtype=float)
        if not np.isfinite(matrix).all():
            raise ValueError("UMAP requires finite observations without missing values")
        if not 2 <= args.n_neighbors < len(matrix):
            raise ValueError("n-neighbors must be at least 2 and smaller than the row count")
        if not 1 <= args.n_components < len(matrix) - 1 or not 0 <= args.seed <= 2147483647:
            raise ValueError("check n-components against row count and supply a nonnegative 32-bit seed")
        image = bool(args.output and Path(args.output).suffix.lower() in (".png", ".jpg", ".svg"))
        if args.output and not image and Path(args.output).suffix.lower() != ".json":
            raise ValueError("expected a JSON, PNG, JPG or SVG output")
        if image and args.n_components < 2:
            raise ValueError("a scatter plot requires at least two dimensions; use JSON for 1D")
        if args.input and args.output and Path(args.output).exists() and Path(args.input).samefile(args.output):
            raise ValueError("output would replace the input")

        import umap  # type: ignore[import-not-found]

        # Keep the original layout on both sides of the umap-learn 0.6 change.
        options = {"compatibility_layout": True} if "compatibility_layout" in inspect.signature(umap.UMAP).parameters else {}
        reducer = umap.UMAP(
            n_components=args.n_components, n_neighbors=args.n_neighbors,
            random_state=args.seed, n_jobs=1, **options,
        )
        embedding = reducer.fit_transform(matrix)
        if not np.isfinite(embedding).all():
            raise ValueError("UMAP produced non-finite coordinates; check the data and neighborhood size")

        embedding_df = pd.DataFrame(
            embedding,
            columns=[f"UMAP{i+1}" for i in range(args.n_components)],
            index=numeric_df.index,
        )

        result: dict[str, object]
        if args.output:
            output_path = Path(args.output)
            output_path.parent.mkdir(parents=True, exist_ok=True)
            if image:
                import matplotlib
                matplotlib.use("Agg")
                import matplotlib.pyplot as plt

                fig, ax = plt.subplots(figsize=(8, 6))
                try:
                    ax.scatter(embedding[:, 0], embedding[:, 1], s=50, alpha=0.7)
                    if len(embedding_df) <= 100:
                        for i, label in enumerate(embedding_df.index):
                            ax.annotate(label, (embedding[i, 0], embedding[i, 1]), fontsize=8)
                    ax.set_xlabel("UMAP1")
                    ax.set_ylabel("UMAP2")
                    ax.set_title("UMAP Projection" if args.input else "UMAP Projection (demo)")
                    fig.savefig(output_path, dpi=150, bbox_inches="tight")
                finally:
                    plt.close(fig)
            else:
                output_path.write_text(
                    embedding_df.to_json(orient="index", indent=2) + "\n",
                    encoding="utf-8",
                )
            result = {"status": "ok", "output": str(output_path), "shape": list(embedding.shape)}
        else:
            result = {
                "status": "ok",
                "shape": list(embedding.shape),
                "embedding_sample": embedding_df.head(5).to_dict(orient="index"),
                "message": "UMAP embedding computed. Use --output to save.",
            }
        result.update(demo=not args.input, seed=args.seed, n_neighbors=args.n_neighbors)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0
    except Exception as exc:
        print(json.dumps({"status": "error", "error": str(exc)}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
