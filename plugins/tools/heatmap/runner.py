#!/usr/bin/env python3
"""Python heatmap visualization workspace tool."""

from __future__ import annotations

import argparse
import importlib.util
import json
import sys
from pathlib import Path


def missing(packages: list[str]) -> list[str]:
    return [pkg for pkg in packages if importlib.util.find_spec(pkg) is None]


def main() -> int:
    parser = argparse.ArgumentParser(description="SuperMedicine Python heatmap tool")
    parser.add_argument("--input", default=None, help="CSV/TSV data matrix path")
    parser.add_argument("--output", default=None, help="Output PNG image path")
    parser.add_argument("--tool-kind", choices=["heatmap"], default="heatmap")
    parser.add_argument("--check-deps", action="store_true")
    args = parser.parse_args()

    required = ["pandas", "matplotlib", "seaborn"]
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
                if package == "seaborn" and not callable(getattr(loaded, "heatmap", None)):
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
        import pandas as pd

        if args.input:
            input_path = Path(args.input)
            if not input_path.is_file():
                raise FileNotFoundError(f"input file not found: {args.input}")
            sep = "\t" if input_path.suffix.lower() in (".tsv", ".tab") else ","
            df = pd.read_csv(input_path, sep=sep)
        else:
            df = pd.DataFrame(
                {
                    "gene_a": [1.2, 3.4, 2.1, 4.5, 0.8],
                    "gene_b": [2.3, 1.1, 4.2, 0.9, 3.6],
                    "gene_c": [3.1, 2.8, 1.5, 3.2, 2.0],
                    "gene_d": [0.5, 4.1, 2.9, 1.3, 3.8],
                },
                index=["sample_1", "sample_2", "sample_3", "sample_4", "sample_5"],
            )

        numeric_df = df.select_dtypes(include="number")
        if numeric_df.empty:
            raise ValueError("no numeric columns found for heatmap")

        if args.output and Path(args.output).suffix.lower() != ".png":
            raise ValueError("expected a PNG output")
        if args.input and args.output and Path(args.output).exists() and Path(args.input).samefile(args.output):
            raise ValueError("output would replace the input")
        if numeric_df.isna().any().any() or numeric_df.isin([float("inf"), float("-inf")]).any().any():
            raise ValueError("heatmap requires finite numeric values")

        result: dict[str, object]
        if args.output:
            import matplotlib
            matplotlib.use("Agg")
            import matplotlib.pyplot as plt
            import seaborn as sns  # type: ignore[import-untyped]

            output_path = Path(args.output)
            output_path.parent.mkdir(parents=True, exist_ok=True)
            fig, ax = plt.subplots(figsize=(8, 6))
            try:
                sns.heatmap(numeric_df, annot=numeric_df.size <= 400, fmt=".2f", cmap="YlOrRd", ax=ax)
                ax.set_title("Heatmap" if args.input else "Heatmap (demo)")
                fig.savefig(output_path, dpi=150, bbox_inches="tight")
            finally:
                plt.close(fig)
            result = {"status": "ok", "output": str(output_path), "shape": list(numeric_df.shape)}
        else:
            result = {
                "status": "ok",
                "shape": list(numeric_df.shape),
                "columns": list(numeric_df.columns),
                "message": "Matrix checked. Use --output to render a PNG.",
            }
        result["demo"] = not args.input
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0
    except Exception as exc:
        print(json.dumps({"status": "error", "error": str(exc)}), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
